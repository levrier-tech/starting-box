//! What the service is told when it starts, through its environment.
//!
//! Secrets are never given as values: a variable names the file that holds
//! one, so that it can be mounted and never appears in a process list.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use ed25519_dalek::SigningKey;
use ed25519_dalek::pkcs8::DecodePrivateKey as _;
use url::{Host, Url};

/// The address of the document a client that describes itself publishes. It
/// is the client's identifier on every brig·id server, and what each person's
/// identifiers here are derived from: it never changes.
pub const CLIENT_DOCUMENT_PATH: &str = "/oauth-client-metadata.json";
pub const KEYS_PATH: &str = "/jwks.json";
pub const CALLBACK_PATH: &str = "/callback";

const DEFAULT_LISTEN: &str = "0.0.0.0:8080";

pub struct Config {
    /// Where the service listens.
    pub listen: SocketAddr,
    /// The address people reach the service at, without a path.
    pub public_url: Url,
    /// The brig·id server people sign in with, written as it names itself.
    pub issuer: String,
    /// The directory that holds the database.
    pub data_dir: PathBuf,
    pub client: Client,
}

/// How the brig·id server knows this service.
pub enum Client {
    /// It describes itself: its identifier is the address of a document it
    /// publishes, and it proves who it is with a key of its own. Nothing is
    /// shared with the server, so any server that allows it can be used.
    Described { key: Box<SigningKey> },
    /// It was registered on that server by its administrator, who gave it an
    /// identifier and a secret. For a server of one's own, and development.
    Registered { id: String, secret: String },
}

impl Config {
    /// Reads the configuration from the process environment.
    ///
    /// # Errors
    ///
    /// Says which variable is missing or wrong.
    pub fn from_env() -> Result<Self, String> {
        Self::read(
            |name| std::env::var(name).ok(),
            |path| std::fs::read_to_string(path).map_err(|error| error.to_string()),
        )
    }

    /// Reads the configuration: `variable` gives the value of a variable,
    /// `file` the content of a file.
    ///
    /// # Errors
    ///
    /// Says which variable is missing or wrong.
    pub fn read(
        variable: impl Fn(&str) -> Option<String>,
        file: impl Fn(&Path) -> Result<String, String>,
    ) -> Result<Self, String> {
        let variable = |name: &str| variable(name).filter(|value| !value.is_empty());
        let required = |name: &str| variable(name).ok_or_else(|| format!("{name} is not set"));
        let secret_file = |name: &str| -> Result<Option<String>, String> {
            variable(name)
                .map(|path| {
                    file(Path::new(&path))
                        .map_err(|reason| format!("{name}: cannot read {path}: {reason}"))
                })
                .transpose()
        };

        let listen = variable("VIA_LISTEN").unwrap_or_else(|| DEFAULT_LISTEN.to_owned());
        let listen = listen
            .parse()
            .map_err(|_| format!("VIA_LISTEN: `{listen}` is not an address and a port"))?;

        let public_url = required("VIA_PUBLIC_URL")?;
        let public_url = origin(&public_url)
            .ok_or_else(|| format!("VIA_PUBLIC_URL: `{public_url}` must be an https address without a path (http is accepted for this machine only)"))?;

        let issuer = required("VIA_ISSUER")?;
        if !Url::parse(&issuer).is_ok_and(|url| reachable(&url) && url.query().is_none()) {
            return Err(format!(
                "VIA_ISSUER: `{issuer}` must be the https address of a brig·id server (http is accepted for this machine only)"
            ));
        }

        let data_dir = PathBuf::from(required("VIA_DATA_DIR")?);

        let key = secret_file("VIA_SIGNING_KEY_FILE")?;
        let secret = secret_file("VIA_CLIENT_SECRET_FILE")?;
        let client = match (key, variable("VIA_CLIENT_ID"), secret) {
            (Some(pem), None, None) => {
                if public_url.scheme() != "https" {
                    return Err("VIA_SIGNING_KEY_FILE: a service that describes itself needs an https VIA_PUBLIC_URL; register it on the server instead (VIA_CLIENT_ID and VIA_CLIENT_SECRET_FILE)".to_owned());
                }
                let key = SigningKey::from_pkcs8_pem(pem.trim()).map_err(|_| {
                    "VIA_SIGNING_KEY_FILE: not an Ed25519 private key in PEM (PKCS #8)".to_owned()
                })?;
                Client::Described { key: Box::new(key) }
            }
            (None, Some(id), Some(secret)) => Client::Registered {
                id,
                secret: secret.trim().to_owned(),
            },
            _ => {
                return Err(
                    "set either VIA_SIGNING_KEY_FILE, or VIA_CLIENT_ID and VIA_CLIENT_SECRET_FILE"
                        .to_owned(),
                );
            }
        };

        Ok(Self {
            listen,
            public_url,
            issuer,
            data_dir,
            client,
        })
    }

    /// The address of a page of the service.
    ///
    /// # Panics
    ///
    /// Never for a path that starts with `/`.
    #[must_use]
    pub fn url(&self, path: &str) -> String {
        self.public_url
            .join(path)
            .expect("a path joins an origin")
            .into()
    }

    /// The identifier the brig·id server knows this service by.
    #[must_use]
    pub fn client_id(&self) -> String {
        match &self.client {
            Client::Described { .. } => self.url(CLIENT_DOCUMENT_PATH),
            Client::Registered { id, .. } => id.clone(),
        }
    }

    /// Where the brig·id server sends people back.
    #[must_use]
    pub fn redirect_uri(&self) -> String {
        self.url(CALLBACK_PATH)
    }

    /// Whether people reach the service over https, which decides how its
    /// cookies are written.
    #[must_use]
    pub fn secure(&self) -> bool {
        self.public_url.scheme() == "https"
    }
}

/// `value` as the address of a site and nothing more.
fn origin(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (reachable(&url) && url.path() == "/" && url.query().is_none()).then_some(url)
}

/// Whether `url` is an address the service may use: https, or http on this
/// machine, where nothing can listen in between.
pub(crate) fn reachable(url: &Url) -> bool {
    let plain = url.username().is_empty() && url.password().is_none() && url.fragment().is_none();
    let local = match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    plain && url.host().is_some() && (url.scheme() == "https" || (url.scheme() == "http" && local))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An Ed25519 private key made for these tests.
    pub const KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g\n-----END PRIVATE KEY-----\n";

    fn read(variables: &[(&str, &str)]) -> Result<Config, String> {
        Config::read(
            |name| {
                variables
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            },
            |path| match path.to_str() {
                Some("/run/key.pem") => Ok(KEY_PEM.to_owned()),
                Some("/run/secret") => Ok("s3cret\n".to_owned()),
                Some("/run/not-a-key") => Ok("hello".to_owned()),
                _ => Err("no such file".to_owned()),
            },
        )
    }

    const DESCRIBED: [(&str, &str); 4] = [
        ("VIA_PUBLIC_URL", "https://via.example"),
        ("VIA_ISSUER", "https://id.example"),
        ("VIA_DATA_DIR", "/data"),
        ("VIA_SIGNING_KEY_FILE", "/run/key.pem"),
    ];

    fn with(
        base: &[(&'static str, &'static str)],
        name: &'static str,
        value: &'static str,
    ) -> Vec<(&'static str, &'static str)> {
        let mut variables: Vec<_> = base
            .iter()
            .copied()
            .filter(|(key, _)| *key != name)
            .collect();
        variables.push((name, value));
        variables
    }

    #[test]
    fn a_service_that_describes_itself_is_named_by_its_document() {
        let config = read(&DESCRIBED).unwrap();
        assert_eq!(config.listen.to_string(), "0.0.0.0:8080");
        assert_eq!(
            config.client_id(),
            "https://via.example/oauth-client-metadata.json"
        );
        assert_eq!(config.redirect_uri(), "https://via.example/callback");
        assert!(config.secure());
        assert!(matches!(config.client, Client::Described { .. }));
    }

    #[test]
    fn a_registered_service_uses_what_the_server_gave_it() {
        let config = read(&[
            ("VIA_LISTEN", "127.0.0.1:4000"),
            ("VIA_PUBLIC_URL", "http://localhost:4000"),
            ("VIA_ISSUER", "http://localhost:3000"),
            ("VIA_DATA_DIR", "/data"),
            ("VIA_CLIENT_ID", "abc"),
            ("VIA_CLIENT_SECRET_FILE", "/run/secret"),
        ])
        .unwrap();
        assert_eq!(config.listen.to_string(), "127.0.0.1:4000");
        assert_eq!(config.client_id(), "abc");
        assert_eq!(config.redirect_uri(), "http://localhost:4000/callback");
        assert!(!config.secure());
        let Client::Registered { secret, .. } = config.client else {
            panic!("expected a registered client");
        };
        assert_eq!(secret, "s3cret");
    }

    #[test]
    fn says_which_variable_is_missing() {
        for name in ["VIA_PUBLIC_URL", "VIA_ISSUER", "VIA_DATA_DIR"] {
            let error = read(&with(&DESCRIBED, name, "")).err().unwrap();
            assert_eq!(error, format!("{name} is not set"));
        }
    }

    #[test]
    fn refuses_an_address_that_is_not_a_site() {
        for url in [
            "via.example",
            "http://via.example",
            "https://via.example/app",
            "https://via.example/?a=b",
            "https://user@via.example",
            "ftp://via.example",
        ] {
            let error = read(&with(&DESCRIBED, "VIA_PUBLIC_URL", url))
                .err()
                .unwrap();
            assert!(error.starts_with("VIA_PUBLIC_URL"), "{url}: {error}");
        }
        for url in ["id.example", "http://id.example", "https://id.example/?a=b"] {
            let error = read(&with(&DESCRIBED, "VIA_ISSUER", url)).err().unwrap();
            assert!(error.starts_with("VIA_ISSUER"), "{url}: {error}");
        }
    }

    #[test]
    fn wants_one_way_to_be_known_and_only_one() {
        let neither: Vec<_> = DESCRIBED[..3].to_vec();
        assert!(read(&neither).err().unwrap().starts_with("set either"));

        let both = with(
            &with(&DESCRIBED, "VIA_CLIENT_ID", "abc"),
            "VIA_CLIENT_SECRET_FILE",
            "/run/secret",
        );
        assert!(read(&both).err().unwrap().starts_with("set either"));

        let half = with(&neither, "VIA_CLIENT_ID", "abc");
        assert!(read(&half).err().unwrap().starts_with("set either"));
    }

    #[test]
    fn a_service_that_describes_itself_must_be_on_https() {
        let error = read(&with(&DESCRIBED, "VIA_PUBLIC_URL", "http://localhost:4000"))
            .err()
            .unwrap();
        assert!(error.starts_with("VIA_SIGNING_KEY_FILE"), "{error}");
    }

    #[test]
    fn says_which_file_is_wrong() {
        let error = read(&with(&DESCRIBED, "VIA_SIGNING_KEY_FILE", "/run/missing"))
            .err()
            .unwrap();
        assert_eq!(
            error,
            "VIA_SIGNING_KEY_FILE: cannot read /run/missing: no such file"
        );

        let error = read(&with(&DESCRIBED, "VIA_SIGNING_KEY_FILE", "/run/not-a-key"))
            .err()
            .unwrap();
        assert!(error.contains("not an Ed25519 private key"), "{error}");
    }
}
