//! Signed tokens, with the one algorithm brig·id uses: EdDSA on Ed25519.
//!
//! A token is three base64url parts, `header.payload.signature`. Accepting a
//! single algorithm, named in the code and never read from the token, is what
//! keeps this small: there is no algorithm to confuse.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

const ALGORITHM: &str = "EdDSA";

/// A token longer than this is not read: an ID token of brig·id is well under
/// it, even for a person who shows many identities.
const MAX_TOKEN_BYTES: usize = 64 * 1024;

/// A public key as a server publishes it (RFC 8037).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Jwk {
    pub kty: String,
    pub crv: String,
    pub x: String,
    pub kid: String,
    pub alg: String,
    #[serde(rename = "use")]
    pub usage: String,
}

/// The keys a server publishes.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct JwkSet {
    pub keys: Vec<serde_json::Value>,
}

impl JwkSet {
    /// The Ed25519 signing key of that name, if the set has one. Keys of
    /// another kind are skipped, not an error: a server may publish some.
    #[must_use]
    pub fn find(&self, kid: &str) -> Option<VerifyingKey> {
        self.keys
            .iter()
            .filter_map(|key| serde_json::from_value::<Jwk>(key.clone()).ok())
            .find(|key| key.kid == kid && key.kty == "OKP" && key.crv == "Ed25519")
            .and_then(|key| {
                let bytes: [u8; 32] = URL_SAFE_NO_PAD.decode(key.x).ok()?.try_into().ok()?;
                VerifyingKey::from_bytes(&bytes).ok()
            })
    }
}

impl Jwk {
    /// The public half of `key`, named by its thumbprint (RFC 7638).
    #[must_use]
    pub fn of(key: &SigningKey) -> Self {
        let x = URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes());
        // The members required for this kind of key, in alphabetical order
        // and without spaces: that is what RFC 7638 hashes.
        let canonical = format!(r#"{{"crv":"Ed25519","kty":"OKP","x":"{x}"}}"#);
        let kid = URL_SAFE_NO_PAD.encode(Sha256::digest(canonical));
        Self {
            kty: "OKP".to_owned(),
            crv: "Ed25519".to_owned(),
            x,
            kid,
            alg: ALGORITHM.to_owned(),
            usage: "sig".to_owned(),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Header<'a> {
    alg: &'a str,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    typ: Option<&'a str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kid: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Not three base64url parts holding JSON.
    Malformed,
    /// Signed with something else than EdDSA.
    Algorithm,
    /// Names no key, or a key the set does not have.
    UnknownKey,
    Signature,
}

/// The name of the key a token says it was signed with, read before anything
/// is verified: only good for choosing a key.
#[must_use]
pub fn key_id(token: &str) -> Option<String> {
    let header = token.split('.').next()?;
    let header = URL_SAFE_NO_PAD.decode(header).ok()?;
    let header: Header = serde_json::from_slice(&header).ok()?;
    header.kid.map(str::to_owned)
}

/// Signs `claims` with `key`, as a token of type `typ`.
///
/// # Panics
///
/// If `claims` cannot be written as JSON, which its type decides.
#[must_use]
pub fn sign(key: &SigningKey, typ: &str, claims: &impl Serialize) -> String {
    let jwk = Jwk::of(key);
    let header = Header {
        alg: ALGORITHM,
        typ: Some(typ),
        kid: Some(&jwk.kid),
    };
    let encode = |value: Vec<u8>| URL_SAFE_NO_PAD.encode(value);
    let header = encode(serde_json::to_vec(&header).expect("a header is plain JSON"));
    let claims = encode(serde_json::to_vec(claims).expect("claims are plain JSON"));
    let signed = format!("{header}.{claims}");
    let signature = key.sign(signed.as_bytes());
    format!("{signed}.{}", encode(signature.to_bytes().to_vec()))
}

/// The payload of `token`, once its signature is verified with the key of
/// `keys` it names. What the payload says is not checked here.
///
/// # Errors
///
/// When the token is not one, is not signed with EdDSA, names no key of
/// `keys`, or its signature is not that key's.
pub fn verify(token: &str, keys: &JwkSet) -> Result<Vec<u8>, Error> {
    if token.len() > MAX_TOKEN_BYTES {
        return Err(Error::Malformed);
    }
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Error::Malformed);
    };
    let decode = |part: &str| URL_SAFE_NO_PAD.decode(part).map_err(|_| Error::Malformed);

    let header_bytes = decode(header)?;
    let parsed: Header = serde_json::from_slice(&header_bytes).map_err(|_| Error::Malformed)?;
    if parsed.alg != ALGORITHM {
        return Err(Error::Algorithm);
    }
    let key = parsed
        .kid
        .and_then(|kid| keys.find(kid))
        .ok_or(Error::UnknownKey)?;

    let signature = Signature::from_slice(&decode(signature)?).map_err(|_| Error::Malformed)?;
    let signed = &token[..header.len() + 1 + payload.len()];
    key.verify_strict(signed.as_bytes(), &signature)
        .map_err(|_| Error::Signature)?;
    decode(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }

    fn set(keys: &[&SigningKey]) -> JwkSet {
        JwkSet {
            keys: keys
                .iter()
                .map(|key| serde_json::to_value(Jwk::of(key)).unwrap())
                .collect(),
        }
    }

    #[test]
    fn a_signed_token_is_read_back_with_the_key_it_names() {
        let (one, two) = (key(1), key(2));
        let token = sign(&two, "JWT", &serde_json::json!({ "sub": "someone" }));
        let payload = verify(&token, &set(&[&one, &two])).unwrap();
        assert_eq!(payload, br#"{"sub":"someone"}"#);
        assert_eq!(key_id(&token), Some(Jwk::of(&two).kid));
    }

    #[test]
    fn the_public_key_and_its_name_are_those_of_rfc_8037() {
        // RFC 8037, appendix A.1 to A.3.
        let private: [u8; 32] = URL_SAFE_NO_PAD
            .decode("nWGxne_9WmC6hEr0kuwsxERJxWl7MmkZcDusAxyuf2A")
            .unwrap()
            .try_into()
            .unwrap();
        let jwk = Jwk::of(&SigningKey::from_bytes(&private));
        assert_eq!(jwk.x, "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo");
        assert_eq!(jwk.kid, "kPrK_qmxVWaYVA9wwBF6Iuo3vVzz7TxHCTwXBygrS4k");
    }

    #[test]
    fn a_token_signed_by_another_key_is_refused() {
        let (known, other) = (key(1), key(2));
        let token = sign(&other, "JWT", &serde_json::json!({}));
        assert_eq!(verify(&token, &set(&[&known])), Err(Error::UnknownKey));

        // The right name with the wrong key behind it.
        let forged = sign(&other, "JWT", &serde_json::json!({}));
        let mut published = Jwk::of(&known);
        published.kid = Jwk::of(&other).kid;
        let keys = JwkSet {
            keys: vec![serde_json::to_value(published).unwrap()],
        };
        assert_eq!(verify(&forged, &keys), Err(Error::Signature));
    }

    #[test]
    fn a_changed_payload_is_refused() {
        let signer = key(1);
        let token = sign(&signer, "JWT", &serde_json::json!({ "sub": "someone" }));
        let mut parts: Vec<&str> = token.split('.').collect();
        let other = URL_SAFE_NO_PAD.encode(br#"{"sub":"someone else"}"#);
        parts[1] = &other;
        assert_eq!(
            verify(&parts.join("."), &set(&[&signer])),
            Err(Error::Signature)
        );
    }

    #[test]
    fn only_eddsa_is_accepted() {
        let signer = key(1);
        let kid = Jwk::of(&signer).kid;
        for alg in ["none", "HS256", "RS256", "ES256", "eddsa"] {
            let header = URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"{alg}","kid":"{kid}"}}"#));
            let token = format!("{header}.e30.");
            assert_eq!(
                verify(&token, &set(&[&signer])),
                Err(Error::Algorithm),
                "{alg}"
            );
        }
    }

    #[test]
    fn what_is_not_a_token_is_refused() {
        let keys = set(&[&key(1)]);
        for token in ["", "a.b", "a.b.c.d", "!!.e30.sig", "e30.e30.e30"] {
            assert_eq!(verify(token, &keys), Err(Error::Malformed), "{token:?}");
        }
        let long = "a".repeat(MAX_TOKEN_BYTES + 1);
        assert_eq!(verify(&long, &keys), Err(Error::Malformed));
    }

    #[test]
    fn a_token_must_name_its_key() {
        let signer = key(1);
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"EdDSA"}"#);
        let content = format!("{header}.e30");
        let signature = URL_SAFE_NO_PAD.encode(signer.sign(content.as_bytes()).to_bytes());
        assert_eq!(
            verify(&format!("{content}.{signature}"), &set(&[&signer])),
            Err(Error::UnknownKey)
        );
    }

    #[test]
    fn keys_of_another_kind_are_skipped() {
        let signer = key(1);
        let mut keys = set(&[&signer]);
        keys.keys.insert(
            0,
            serde_json::json!({ "kty": "RSA", "kid": Jwk::of(&signer).kid, "n": "AQAB", "e": "AQAB" }),
        );
        let token = sign(&signer, "JWT", &serde_json::json!({}));
        assert!(verify(&token, &keys).is_ok());
    }
}
