//! Signing in with a brig·id server: OpenID Connect, authorization code flow
//! with PKCE, as the brig·id protocol defines it (§6 of its `protocol.md`).
//!
//! The service asks to be a multi-identity service. A server that grants it
//! lists, in the ID token, the identities the person chose to show; one that
//! does not answers with a single identity and says nothing of its name.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use tokio::sync::Mutex;
use url::Url;

use crate::config::{self, Config};
use crate::jwt::{self, JwkSet};
use crate::store::{Identity, random_token};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// No answer of a brig·id server is larger; one that is, is not read.
const MAX_ANSWER_BYTES: usize = 64 * 1024;
/// How long what a server publishes about itself is trusted before it is
/// read again.
const ENDPOINTS_FRESH: Duration = Duration::from_secs(3600);
/// A token naming a key the service does not have makes it read the server's
/// keys again, but not more often than this.
const KEYS_RELOAD_EVERY: Duration = Duration::from_secs(60);
/// The difference tolerated between this machine's clock and the server's.
const CLOCK_LEEWAY_SECONDS: i64 = 60;
/// A proof of who the service is serves for one request.
const ASSERTION_SECONDS: i64 = 60;
const ASSERTION_TYPE: &str = "urn:ietf:params:oauth:client-assertion-type:jwt-bearer";

/// More identities or longer names than these are a server misbehaving.
const MAX_IDENTITIES: usize = 100;
const MAX_TEXT_CHARS: usize = 200;

#[derive(Debug)]
pub enum Error {
    /// The server could not be read, or what it publishes cannot be used.
    Server(String),
    /// The server refused to exchange the code.
    Refused(String),
    /// The server answered with a token the service cannot accept.
    Token(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Server(reason) => write!(f, "the brig·id server cannot be used: {reason}"),
            Self::Refused(reason) => write!(f, "the brig·id server refused the code: {reason}"),
            Self::Token(reason) => write!(f, "the ID token is not acceptable: {reason}"),
        }
    }
}

/// What the service keeps, in the person's browser, between sending them to
/// the server and seeing them come back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    /// Returned unchanged by the server: ties the answer to this browser.
    pub state: String,
    /// Returned inside the ID token: ties the token to this request.
    pub nonce: String,
    /// The secret half of PKCE: ties the code to whoever asked for it.
    pub verifier: String,
}

/// Who came back from the server.
#[derive(Debug, PartialEq, Eq)]
pub struct SignedIn {
    /// The person's identifier here, on that server.
    pub subject: String,
    pub identities: Vec<Identity>,
}

enum Proof {
    Key(Box<SigningKey>),
    Secret(String),
}

#[derive(Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    #[serde(default)]
    id_token_signing_alg_values_supported: Vec<String>,
}

struct Endpoints {
    authorization: Url,
    token: Url,
    keys: Url,
}

#[derive(Default)]
struct Keys {
    set: JwkSet,
    read_at: Option<Instant>,
}

pub struct Provider {
    issuer: String,
    client_id: String,
    redirect_uri: String,
    proof: Proof,
    http: reqwest::Client,
    endpoints: Mutex<Option<(Instant, Arc<Endpoints>)>>,
    keys: Mutex<Keys>,
}

impl Provider {
    /// # Errors
    ///
    /// When the HTTP client cannot be built.
    pub fn new(config: &Config) -> Result<Self, String> {
        let proof = match &config.client {
            config::Client::Described { key } => Proof::Key(key.clone()),
            config::Client::Registered { secret, .. } => Proof::Secret(secret.clone()),
        };
        let http = reqwest::Client::builder()
            // An address is used as published: following a redirect would
            // send a secret or a code somewhere the server did not name.
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("via/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            issuer: config.issuer.clone(),
            client_id: config.client_id(),
            redirect_uri: config.redirect_uri(),
            proof,
            http,
            endpoints: Mutex::default(),
            keys: Mutex::default(),
        })
    }

    #[must_use]
    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// Starts a sign-in: where to send the person, and what to keep in their
    /// browser until they come back.
    ///
    /// # Errors
    ///
    /// When the server cannot be read.
    pub async fn begin(&self) -> Result<(Url, Pending), Error> {
        let endpoints = self.endpoints().await?;
        let pending = Pending {
            state: random_token(),
            nonce: random_token(),
            verifier: random_token(),
        };
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&pending.verifier));
        let mut url = endpoints.authorization.clone();
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("scope", "openid")
            .append_pair("state", &pending.state)
            .append_pair("nonce", &pending.nonce)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        Ok((url, pending))
    }

    /// Ends a sign-in: exchanges the code the person came back with, and
    /// reads who they are from the ID token. `now` is in Unix seconds.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, refuses the code, or answers with
    /// a token that is not for this request.
    pub async fn finish(&self, pending: &Pending, code: &str, now: i64) -> Result<SignedIn, Error> {
        let endpoints = self.endpoints().await?;
        let token = self.exchange(&endpoints, pending, code, now).await?;
        let payload = self.verified(&endpoints, &token).await?;
        read_claims(&payload, &self.issuer, &self.client_id, &pending.nonce, now)
    }

    async fn exchange(
        &self,
        endpoints: &Endpoints,
        pending: &Pending,
        code: &str,
        now: i64,
    ) -> Result<String, Error> {
        let mut request = self.http.post(endpoints.token.clone());
        let body = {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            form.append_pair("grant_type", "authorization_code")
                .append_pair("code", code)
                .append_pair("redirect_uri", &self.redirect_uri)
                .append_pair("code_verifier", &pending.verifier);
            match &self.proof {
                Proof::Key(key) => {
                    let assertion = jwt::sign(
                        key,
                        "client-authentication+jwt",
                        &Assertion {
                            iss: &self.client_id,
                            sub: &self.client_id,
                            aud: &self.issuer,
                            jti: random_token(),
                            iat: now,
                            exp: now + ASSERTION_SECONDS,
                        },
                    );
                    form.append_pair("client_id", &self.client_id)
                        .append_pair("client_assertion_type", ASSERTION_TYPE)
                        .append_pair("client_assertion", &assertion);
                }
                Proof::Secret(secret) => {
                    // RFC 6749 §2.3.1: each half is form-encoded before the
                    // base64.
                    let encode = |value: &str| -> String {
                        url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
                    };
                    let pair = format!("{}:{}", encode(&self.client_id), encode(secret));
                    request = request.header(
                        reqwest::header::AUTHORIZATION,
                        format!("Basic {}", STANDARD.encode(pair)),
                    );
                }
            }
            form.finish()
        };
        let response = request
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .header(reqwest::header::ACCEPT, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|error| Error::Server(describe(&error)))?;
        let status = response.status();
        let body = read_body(response).await?;
        if !status.is_success() {
            let refusal: Refusal = serde_json::from_slice(&body).unwrap_or_default();
            return Err(Error::Refused(format!(
                "{status}: {} {}",
                refusal.error, refusal.error_description
            )));
        }
        let answer: TokenAnswer = serde_json::from_slice(&body)
            .map_err(|_| Error::Server("the token endpoint did not answer with a token".into()))?;
        Ok(answer.id_token)
    }

    /// The payload of `token`, verified with the server's keys. A key the
    /// service has not seen may be one the server just started to use: its
    /// keys are then read again.
    async fn verified(&self, endpoints: &Endpoints, token: &str) -> Result<Vec<u8>, Error> {
        let mut keys = self.keys.lock().await;
        let known = jwt::key_id(token).is_some_and(|kid| keys.set.find(&kid).is_some());
        let may_reload = keys
            .read_at
            .is_none_or(|at| at.elapsed() >= KEYS_RELOAD_EVERY);
        if !known && may_reload {
            keys.set = self.get(&endpoints.keys).await?;
            keys.read_at = Some(Instant::now());
        }
        jwt::verify(token, &keys.set).map_err(|error| {
            Error::Token(match error {
                jwt::Error::Malformed => "it is not a signed token",
                jwt::Error::Algorithm => "it is not signed with EdDSA",
                jwt::Error::UnknownKey => "it names a key the server does not publish",
                jwt::Error::Signature => "its signature is not the server's",
            })
        })
    }

    async fn endpoints(&self) -> Result<Arc<Endpoints>, Error> {
        let mut cached = self.endpoints.lock().await;
        if let Some((read_at, endpoints)) = cached.as_ref() {
            if read_at.elapsed() < ENDPOINTS_FRESH {
                return Ok(Arc::clone(endpoints));
            }
        }
        let address = format!(
            "{}/.well-known/openid-configuration",
            self.issuer.trim_end_matches('/')
        );
        let address = Url::parse(&address).map_err(|error| Error::Server(error.to_string()))?;
        let discovery: Discovery = self.get(&address).await?;
        if discovery.issuer != self.issuer {
            return Err(Error::Server(format!(
                "it names itself {}, not {}",
                discovery.issuer, self.issuer
            )));
        }
        if !discovery
            .id_token_signing_alg_values_supported
            .iter()
            .any(|algorithm| algorithm == "EdDSA")
        {
            return Err(Error::Server("it does not sign with EdDSA".to_owned()));
        }
        let endpoint = |name: &str, value: &str| {
            Url::parse(value)
                .ok()
                .filter(config::reachable)
                .ok_or_else(|| Error::Server(format!("its {name} is not an address to use")))
        };
        let endpoints = Arc::new(Endpoints {
            authorization: endpoint("authorization_endpoint", &discovery.authorization_endpoint)?,
            token: endpoint("token_endpoint", &discovery.token_endpoint)?,
            keys: endpoint("jwks_uri", &discovery.jwks_uri)?,
        });
        *cached = Some((Instant::now(), Arc::clone(&endpoints)));
        Ok(endpoints)
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, address: &Url) -> Result<T, Error> {
        let response = self
            .http
            .get(address.clone())
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|error| Error::Server(describe(&error)))?;
        if !response.status().is_success() {
            return Err(Error::Server(format!(
                "{address} answered {}",
                response.status()
            )));
        }
        let body = read_body(response).await?;
        serde_json::from_slice(&body)
            .map_err(|_| Error::Server(format!("{address} is not the document expected")))
    }
}

/// The whole chain of causes, since the first line of a network error rarely
/// says why.
fn describe(error: &reqwest::Error) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| Error::Server(describe(&error)))?
    {
        if body.len() + chunk.len() > MAX_ANSWER_BYTES {
            return Err(Error::Server("its answer is too large".to_owned()));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// What the service signs to prove who it is at the token endpoint
/// (RFC 7523): about itself, for that server, for one request.
#[derive(Serialize)]
struct Assertion<'a> {
    iss: &'a str,
    sub: &'a str,
    aud: &'a str,
    jti: String,
    iat: i64,
    exp: i64,
}

#[derive(Deserialize)]
struct TokenAnswer {
    id_token: String,
}

#[derive(Default, Deserialize)]
struct Refusal {
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: String,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    aud: Audience,
    exp: i64,
    iat: i64,
    nonce: Option<String>,
    brigid_identities: Option<Vec<Shown>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Several(Vec<String>),
}

/// One identity as a multi-identity service receives it. The attributes the
/// person may have accepted for it are not read: the service asks for none.
#[derive(Deserialize)]
struct Shown {
    sub: String,
    name: String,
    icon: String,
    color: String,
}

/// Reads who signed in from the payload of a verified ID token, after
/// checking that the token is this server's, for this service, for this
/// request, and still valid.
fn read_claims(
    payload: &[u8],
    issuer: &str,
    client_id: &str,
    nonce: &str,
    now: i64,
) -> Result<SignedIn, Error> {
    let claims: Claims =
        serde_json::from_slice(payload).map_err(|_| Error::Token("a claim is missing"))?;
    if claims.iss != issuer {
        return Err(Error::Token("it comes from another server"));
    }
    let for_this_service = match &claims.aud {
        Audience::One(audience) => audience == client_id,
        Audience::Several(audiences) => audiences.len() == 1 && audiences[0] == client_id,
    };
    if !for_this_service {
        return Err(Error::Token("it is for another service"));
    }
    if claims.exp + CLOCK_LEEWAY_SECONDS <= now {
        return Err(Error::Token("it has expired"));
    }
    if claims.iat - CLOCK_LEEWAY_SECONDS > now {
        return Err(Error::Token("it is dated in the future"));
    }
    if claims.nonce.as_deref() != Some(nonce) {
        return Err(Error::Token("it answers another request"));
    }
    let short = |text: &str| !text.is_empty() && text.chars().count() <= MAX_TEXT_CHARS;
    if !short(&claims.sub) {
        return Err(Error::Token("its subject is empty or too long"));
    }

    let identities = match claims.brigid_identities {
        // The server shows one identity at a time: the subject is that
        // identity's, and nothing says what it looks like.
        None => vec![Identity {
            subject: claims.sub.clone(),
            name: None,
            icon: None,
            color: None,
        }],
        Some(shown) => {
            if shown.is_empty() || shown.len() > MAX_IDENTITIES {
                return Err(Error::Token("it lists no identity, or too many"));
            }
            let mut identities: Vec<Identity> = Vec::with_capacity(shown.len());
            for one in shown {
                let fits = short(&one.sub)
                    && short(&one.name)
                    && one.icon.chars().count() <= MAX_TEXT_CHARS
                    && one.color.chars().count() <= MAX_TEXT_CHARS;
                if !fits {
                    return Err(Error::Token("an identity is empty or too long"));
                }
                if identities.iter().any(|seen| seen.subject == one.sub) {
                    return Err(Error::Token("it lists an identity twice"));
                }
                identities.push(Identity {
                    subject: one.sub,
                    name: Some(one.name),
                    icon: Some(one.icon),
                    color: Some(one.color),
                });
            }
            identities
        }
    };
    Ok(SignedIn {
        subject: claims.sub,
        identities,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const ISSUER: &str = "https://id.example";
    const CLIENT: &str = "https://via.example/oauth-client-metadata.json";
    const NOW: i64 = 1_800_000_000;

    fn claims() -> Value {
        json!({
            "iss": ISSUER,
            "sub": "projection",
            "aud": CLIENT,
            "exp": NOW + 300,
            "iat": NOW,
            "auth_time": NOW - 10,
            "nonce": "n",
            "jti": "1",
            "brigid_identities": [
                { "sub": "a", "name": "Maison", "icon": "icon:ph:leaf", "color": "amber", "given_name": "Ada" },
                { "sub": "b", "name": "Travail", "icon": "icon:ph:briefcase", "color": "cyan" }
            ]
        })
    }

    fn read(claims: &Value) -> Result<SignedIn, Error> {
        read_claims(
            &serde_json::to_vec(claims).unwrap(),
            ISSUER,
            CLIENT,
            "n",
            NOW,
        )
    }

    fn refusal(claims: &Value) -> &'static str {
        match read(claims) {
            Err(Error::Token(reason)) => reason,
            other => panic!("expected a refused token, got {other:?}"),
        }
    }

    fn changed(name: &str, value: Value) -> Value {
        let mut claims = claims();
        claims[name] = value;
        claims
    }

    #[test]
    fn reads_the_identities_the_person_chose_to_show() {
        let signed_in = read(&claims()).unwrap();
        assert_eq!(signed_in.subject, "projection");
        let names: Vec<_> = signed_in
            .identities
            .iter()
            .map(|identity| {
                (
                    identity.subject.as_str(),
                    identity.name.as_deref(),
                    identity.color.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            names,
            [
                ("a", Some("Maison"), Some("amber")),
                ("b", Some("Travail"), Some("cyan"))
            ]
        );
    }

    #[test]
    fn a_server_that_shows_one_identity_gives_it_without_a_name() {
        let mut claims = claims();
        claims.as_object_mut().unwrap().remove("brigid_identities");
        let signed_in = read(&claims).unwrap();
        assert_eq!(
            signed_in.identities,
            [Identity {
                subject: "projection".to_owned(),
                name: None,
                icon: None,
                color: None
            }]
        );
    }

    #[test]
    fn a_token_from_or_for_someone_else_is_refused() {
        assert_eq!(
            refusal(&changed("iss", json!("https://other.example"))),
            "it comes from another server"
        );
        assert_eq!(
            refusal(&changed("aud", json!("https://other.example/doc"))),
            "it is for another service"
        );
        assert_eq!(
            refusal(&changed("aud", json!([CLIENT, "other"]))),
            "it is for another service"
        );
        assert!(read(&changed("aud", json!([CLIENT]))).is_ok());
        assert_eq!(
            refusal(&changed("nonce", json!("other"))),
            "it answers another request"
        );
        assert_eq!(
            refusal(&changed("nonce", Value::Null)),
            "it answers another request"
        );
    }

    #[test]
    fn a_token_is_valid_for_its_time_only() {
        assert_eq!(
            refusal(&changed("exp", json!(NOW - CLOCK_LEEWAY_SECONDS))),
            "it has expired"
        );
        assert!(read(&changed("exp", json!(NOW - CLOCK_LEEWAY_SECONDS + 1))).is_ok());
        assert_eq!(
            refusal(&changed("iat", json!(NOW + CLOCK_LEEWAY_SECONDS + 1))),
            "it is dated in the future"
        );
    }

    #[test]
    fn a_token_that_does_not_say_who_is_refused() {
        for name in ["iss", "sub", "aud", "exp", "iat"] {
            let mut claims = claims();
            claims.as_object_mut().unwrap().remove(name);
            assert_eq!(refusal(&claims), "a claim is missing", "{name}");
        }
        assert_eq!(
            refusal(&changed("sub", json!(""))),
            "its subject is empty or too long"
        );
        assert_eq!(
            refusal(&changed("brigid_identities", json!([]))),
            "it lists no identity, or too many"
        );
        let twice = json!([
            { "sub": "a", "name": "One", "icon": "", "color": "" },
            { "sub": "a", "name": "Two", "icon": "", "color": "" }
        ]);
        assert_eq!(
            refusal(&changed("brigid_identities", twice)),
            "it lists an identity twice"
        );
        let nameless = json!([{ "sub": "a", "name": "", "icon": "", "color": "" }]);
        assert_eq!(
            refusal(&changed("brigid_identities", nameless)),
            "an identity is empty or too long"
        );
        let long = json!([{ "sub": "a", "name": "n".repeat(MAX_TEXT_CHARS + 1), "icon": "", "color": "" }]);
        assert_eq!(
            refusal(&changed("brigid_identities", long)),
            "an identity is empty or too long"
        );
    }
}
