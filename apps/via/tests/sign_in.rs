//! The whole sign-in, as a browser lives it, against a brig·id server made up
//! for the test: it publishes what a real one publishes, checks what a real
//! one checks at its token endpoint, and can be told to misbehave.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use via::config::Config;
use via::jwt::{self, Jwk, JwkSet};
use via::oidc::Provider;
use via::store::Store;

/// The address people would reach the service at. Nothing listens there: the
/// test talks to the service where it really listens, and only compares.
const PUBLIC_URL: &str = "https://via.example";
const CLIENT_DOCUMENT: &str = "https://via.example/oauth-client-metadata.json";
const KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g\n-----END PRIVATE KEY-----\n";

fn now() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap()
}

// ---------------------------------------------------------------------------
// The made-up brig·id server
// ---------------------------------------------------------------------------

/// How the made-up server knows the service.
#[derive(Clone)]
enum Known {
    /// By the document the service publishes, read where it really listens.
    Described {
        via: String,
    },
    Registered {
        id: String,
        secret: String,
    },
}

/// What the made-up server does differently from an honest one.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Fault {
    #[default]
    None,
    /// The person refuses on the linking page.
    Denies,
    /// The token answers another request.
    WrongNonce,
    /// The token is signed with a key the server does not publish.
    UnpublishedKey,
    /// The answer does not name the server.
    NoIssuerInAnswer,
}

struct Grant {
    client_id: String,
    redirect_uri: String,
    challenge: String,
    nonce: String,
}

struct Server {
    issuer: String,
    key: SigningKey,
    known: Known,
    /// Whether this server lets the service see several identities together.
    multi_identity: bool,
    fault: Mutex<Fault>,
    codes: Mutex<HashMap<String, Grant>>,
    /// The identifiers of the assertions already seen: each serves once.
    seen: Mutex<Vec<String>>,
}

async fn start_server(known: impl FnOnce(&str) -> Known, multi_identity: bool) -> Arc<Server> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let server = Arc::new(Server {
        known: known(&issuer),
        issuer,
        key: SigningKey::from_bytes(&[7; 32]),
        multi_identity,
        fault: Mutex::default(),
        codes: Mutex::default(),
        seen: Mutex::default(),
    });
    let router = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/.well-known/jwks.json", get(keys))
        .route("/authorize", get(authorize))
        .route("/token", post(token))
        .with_state(Arc::clone(&server));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    server
}

fn json_answer(status: StatusCode, value: &Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        value.to_string(),
    )
        .into_response()
}

async fn discovery(State(server): State<Arc<Server>>) -> Response {
    json_answer(
        StatusCode::OK,
        &json!({
            "issuer": server.issuer,
            "authorization_endpoint": format!("{}/authorize", server.issuer),
            "token_endpoint": format!("{}/token", server.issuer),
            "jwks_uri": format!("{}/.well-known/jwks.json", server.issuer),
            "response_types_supported": ["code"],
            "id_token_signing_alg_values_supported": ["EdDSA"],
            "code_challenge_methods_supported": ["S256"],
            "client_id_metadata_document_supported": true,
        }),
    )
}

async fn keys(State(server): State<Arc<Server>>) -> Response {
    json_answer(StatusCode::OK, &json!({ "keys": [Jwk::of(&server.key)] }))
}

/// The document a service that describes itself publishes, read the way a
/// brig·id server checks it.
async fn described_client(via: &str, client_id: &str) -> Result<Value, &'static str> {
    if client_id != CLIENT_DOCUMENT {
        return Err("unknown client");
    }
    let document = reqwest::get(format!("{via}/oauth-client-metadata.json"))
        .await
        .map_err(|_| "document not read")?
        .text()
        .await
        .map_err(|_| "document not read")?;
    let document: Value = serde_json::from_str(&document).map_err(|_| "document not JSON")?;
    if document["client_id"] != client_id {
        return Err("the document names another client");
    }
    if document["token_endpoint_auth_method"] != "private_key_jwt" {
        return Err("the document does not declare private_key_jwt");
    }
    Ok(document)
}

async fn authorize(
    State(server): State<Arc<Server>>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let get = |name: &str| query.get(name).cloned().unwrap_or_default();
    let (client_id, redirect_uri) = (get("client_id"), get("redirect_uri"));
    // A wrong client or redirect address is answered here, never redirected.
    let registered = match &server.known {
        Known::Described { via } => match described_client(via, &client_id).await {
            Ok(document) => document["redirect_uris"]
                .as_array()
                .is_some_and(|uris| uris.iter().any(|uri| uri == redirect_uri.as_str())),
            Err(reason) => return (StatusCode::BAD_REQUEST, reason).into_response(),
        },
        Known::Registered { id, .. } => {
            *id == client_id && redirect_uri == format!("{PUBLIC_URL}/callback")
        }
    };
    if !registered {
        return (
            StatusCode::BAD_REQUEST,
            "unknown client or redirect address",
        )
            .into_response();
    }
    let well_formed = get("response_type") == "code"
        && get("scope").split(' ').any(|scope| scope == "openid")
        && get("code_challenge_method") == "S256"
        && get("code_challenge").len() == 43
        && !get("state").is_empty();
    if !well_formed {
        return (StatusCode::BAD_REQUEST, "malformed request").into_response();
    }

    let fault = *server.fault.lock().unwrap();
    let mut back = url::Url::parse(&redirect_uri).unwrap();
    if fault == Fault::Denies {
        back.query_pairs_mut().append_pair("error", "access_denied");
    } else {
        let code = format!("code-{}", server.codes.lock().unwrap().len());
        back.query_pairs_mut().append_pair("code", &code);
        server.codes.lock().unwrap().insert(
            code,
            Grant {
                client_id,
                redirect_uri,
                challenge: get("code_challenge"),
                nonce: get("nonce"),
            },
        );
    }
    back.query_pairs_mut().append_pair("state", &get("state"));
    if fault != Fault::NoIssuerInAnswer {
        back.query_pairs_mut().append_pair("iss", &server.issuer);
    }
    (
        StatusCode::SEE_OTHER,
        [(header::LOCATION, String::from(back))],
    )
        .into_response()
}

fn refuse(error: &str) -> Response {
    json_answer(StatusCode::BAD_REQUEST, &json!({ "error": error }))
}

/// Whether `assertion` proves that the request comes from the service: signed
/// by a key it publishes, about itself, for this server, for one use.
async fn proves(server: &Server, via: &str, client_id: &str, assertion: &str) -> bool {
    let Ok(response) = reqwest::get(format!("{via}/jwks.json")).await else {
        return false;
    };
    let Ok(published) = response.text().await else {
        return false;
    };
    let Ok(published) = serde_json::from_str::<JwkSet>(&published) else {
        return false;
    };
    let Ok(payload) = jwt::verify(assertion, &published) else {
        return false;
    };
    let claims: Value = serde_json::from_slice(&payload).unwrap();
    let header = assertion.split('.').next().unwrap();
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).unwrap()).unwrap();
    let jti = claims["jti"].as_str().unwrap_or_default().to_owned();
    let lifetime = claims["exp"].as_i64().unwrap_or_default() - now();
    let fresh = !jti.is_empty() && !server.seen.lock().unwrap().contains(&jti);
    server.seen.lock().unwrap().push(jti);
    fresh
        && header["typ"] == "client-authentication+jwt"
        && claims["iss"] == client_id
        && claims["sub"] == client_id
        && claims["aud"] == server.issuer.as_str()
        && (1..=600).contains(&lifetime)
}

async fn token(State(server): State<Arc<Server>>, headers: HeaderMap, body: String) -> Response {
    let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    let get = |name: &str| form.get(name).cloned().unwrap_or_default();

    let client_id = match &server.known {
        Known::Described { via } => {
            let client_id = get("client_id");
            let typed = get("client_assertion_type")
                == "urn:ietf:params:oauth:client-assertion-type:jwt-bearer";
            if !typed || !proves(&server, via, &client_id, &get("client_assertion")).await {
                return refuse("invalid_client");
            }
            client_id
        }
        Known::Registered { id, secret } => {
            // RFC 6749 §2.3.1: each half is form-encoded before the base64.
            let encode = |value: &str| -> String {
                url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
            };
            let pair = format!("{}:{}", encode(id), encode(secret));
            let expected = format!("Basic {}", STANDARD.encode(pair));
            let given = headers
                .get(header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok());
            if given != Some(expected.as_str()) {
                return refuse("invalid_client");
            }
            id.clone()
        }
    };

    // A code serves once, whatever follows.
    let Some(grant) = server.codes.lock().unwrap().remove(&get("code")) else {
        return refuse("invalid_grant");
    };
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(get("code_verifier")));
    if get("grant_type") != "authorization_code"
        || grant.client_id != client_id
        || grant.redirect_uri != get("redirect_uri")
        || grant.challenge != challenge
    {
        return refuse("invalid_grant");
    }

    let fault = *server.fault.lock().unwrap();
    let mut claims = json!({
        "iss": server.issuer,
        "sub": if server.multi_identity { "projection-1" } else { "identity-1" },
        "aud": client_id,
        "nonce": if fault == Fault::WrongNonce { "another" } else { grant.nonce.as_str() },
        "auth_time": now(),
        "iat": now(),
        "exp": now() + 300,
        "jti": "1",
    });
    if server.multi_identity {
        claims["brigid_identities"] = json!([
            { "sub": "vsid-home", "name": "Maison", "icon": "icon:ph:leaf", "color": "amber" },
            { "sub": "vsid-work", "name": "<Travail>", "icon": "icon:ph:briefcase", "color": "teal" },
        ]);
    }
    let key = if fault == Fault::UnpublishedKey {
        SigningKey::from_bytes(&[8; 32])
    } else {
        server.key.clone()
    };
    json_answer(
        StatusCode::OK,
        &json!({
            "id_token": jwt::sign(&key, "JWT", &claims),
            "access_token": "unused",
            "token_type": "Bearer",
        }),
    )
}

// ---------------------------------------------------------------------------
// The service under test, and a browser
// ---------------------------------------------------------------------------

/// Starts the service with `variables`, and returns where it listens.
async fn start_via(variables: &[(&str, String)]) -> String {
    let config = Config::read(
        |name| {
            variables
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.clone())
        },
        |path| match path.to_str() {
            Some("/run/key.pem") => Ok(KEY_PEM.to_owned()),
            Some("/run/secret") => Ok("s3cr3t+/=\n".to_owned()),
            _ => Err("no such file".to_owned()),
        },
    )
    .unwrap();
    let provider = Provider::new(&config).unwrap();
    let router = via::web::router(config, Store::in_memory().unwrap(), provider);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    address
}

/// The service as it runs for everyone: it describes itself.
async fn described() -> (Arc<Server>, Browser) {
    // The server reads the service's document, and the service the server's:
    // the service's port is taken first, and served once both exist.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let via_address = format!("http://{}", listener.local_addr().unwrap());
    let server = start_server(
        |_| Known::Described {
            via: via_address.clone(),
        },
        true,
    )
    .await;
    let config = Config::read(
        |name| match name {
            "VIA_PUBLIC_URL" => Some(PUBLIC_URL.to_owned()),
            "VIA_ISSUER" => Some(server.issuer.clone()),
            "VIA_DATA_DIR" => Some("/data".to_owned()),
            "VIA_SIGNING_KEY_FILE" => Some("/run/key.pem".to_owned()),
            _ => None,
        },
        |_| Ok(KEY_PEM.to_owned()),
    )
    .unwrap();
    let provider = Provider::new(&config).unwrap();
    let router = via::web::router(config, Store::in_memory().unwrap(), provider);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (server, Browser::new(&via_address))
}

/// The service as someone runs it against a server of their own, where it
/// was registered and may not see several identities together.
async fn registered() -> (Arc<Server>, Browser) {
    let server = start_server(
        |_| Known::Registered {
            id: "client-1".to_owned(),
            // A secret with characters that must be encoded on the way.
            secret: "s3cr3t+/=".to_owned(),
        },
        false,
    )
    .await;
    let via = start_via(&[
        ("VIA_PUBLIC_URL", PUBLIC_URL.to_owned()),
        ("VIA_ISSUER", server.issuer.clone()),
        ("VIA_DATA_DIR", "/data".to_owned()),
        ("VIA_CLIENT_ID", "client-1".to_owned()),
        ("VIA_CLIENT_SECRET_FILE", "/run/secret".to_owned()),
    ])
    .await;
    (server, Browser::new(&via))
}

struct Page {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Page {
    fn location(&self) -> &str {
        self.headers[header::LOCATION].to_str().unwrap()
    }

    fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .map(|value| value.to_str().unwrap())
            .unwrap_or_default()
    }

    fn cookies_set(&self) -> Vec<&str> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|value| value.to_str().unwrap())
            .collect()
    }
}

/// Just enough of a browser: it keeps cookies and follows nothing by itself.
struct Browser {
    http: reqwest::Client,
    via: String,
    cookies: BTreeMap<String, String>,
    language: &'static str,
}

impl Browser {
    fn new(via: &str) -> Self {
        Self {
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
            via: via.to_owned(),
            cookies: BTreeMap::new(),
            language: "en",
        }
    }

    /// Where the service really listens, for an address it gave as public.
    fn local(&self, address: &str) -> String {
        match address.strip_prefix(PUBLIC_URL) {
            Some(path) => format!("{}{path}", self.via),
            None if address.starts_with('/') => format!("{}{address}", self.via),
            None => address.to_owned(),
        }
    }

    async fn send(&mut self, request: reqwest::RequestBuilder) -> Page {
        let cookies: Vec<String> = self
            .cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let response = request
            .header(header::COOKIE, cookies.join("; "))
            .header(header::ACCEPT_LANGUAGE, self.language)
            .send()
            .await
            .unwrap();
        let (status, headers) = (response.status(), response.headers().clone());
        for cookie in headers.get_all(header::SET_COOKIE) {
            let cookie = cookie.to_str().unwrap();
            let (pair, attributes) = cookie.split_once(';').unwrap();
            let (name, value) = pair.split_once('=').unwrap();
            if attributes.contains("Max-Age=0") {
                self.cookies.remove(name);
            } else {
                self.cookies.insert(name.to_owned(), value.to_owned());
            }
        }
        Page {
            status,
            headers,
            body: response.text().await.unwrap(),
        }
    }

    async fn get(&mut self, address: &str) -> Page {
        let request = self.http.get(self.local(address));
        self.send(request).await
    }

    async fn post(&mut self, address: &str, origin: Option<&str>) -> Page {
        let mut request = self.http.post(self.local(address));
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        self.send(request).await
    }

    /// Goes to the brig·id server and comes back, up to the address the
    /// server sends the browser to.
    async fn leave_and_come_back(&mut self) -> String {
        let leaving = self.get("/login").await;
        assert_eq!(leaving.status, StatusCode::SEE_OTHER);
        let answer = self.get(leaving.location()).await;
        assert_eq!(answer.status, StatusCode::SEE_OTHER, "{}", answer.body);
        answer.location().to_owned()
    }

    async fn sign_in(&mut self) -> Page {
        let back = self.leave_and_come_back().await;
        self.get(&back).await
    }
}

// ---------------------------------------------------------------------------
// The tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn someone_signs_in_sees_their_identities_and_signs_out() {
    let (_server, mut browser) = described().await;

    let invitation = browser.get("/").await;
    assert_eq!(invitation.status, StatusCode::OK);
    assert!(invitation.body.contains("Sign in with brig·id"));
    assert!(invitation.body.contains("You will go to 127.0.0.1:"));
    assert!(browser.cookies.is_empty());

    let leaving = browser.get("/login").await;
    assert_eq!(leaving.status, StatusCode::SEE_OTHER);
    let asked: HashMap<String, String> = url::Url::parse(leaving.location())
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect();
    assert_eq!(asked["client_id"], CLIENT_DOCUMENT);
    assert_eq!(asked["redirect_uri"], "https://via.example/callback");
    assert_eq!(asked["response_type"], "code");
    assert_eq!(asked["scope"], "openid");
    assert_eq!(asked["code_challenge_method"], "S256");
    // The cookie that ties the answer to this browser: host-only, not
    // readable by a script, sent when coming back by a link.
    let [cookie] = leaving.cookies_set()[..] else {
        panic!("expected one cookie");
    };
    assert!(cookie.starts_with("__Host-via-sign-in="), "{cookie}");
    for attribute in [
        "Path=/",
        "HttpOnly",
        "Secure",
        "SameSite=Lax",
        "Max-Age=600",
    ] {
        assert!(cookie.contains(attribute), "{cookie}");
    }
    // The secret half of PKCE never leaves in the address.
    let verifier = browser.cookies["__Host-via-sign-in"]
        .split('.')
        .nth(2)
        .unwrap();
    assert!(!leaving.location().contains(verifier));
    assert_eq!(
        asked["code_challenge"],
        URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
    );

    let answer = browser.get(leaving.location()).await;
    let back = browser.get(answer.location()).await;
    assert_eq!(back.status, StatusCode::SEE_OTHER, "{}", back.body);
    assert_eq!(back.location(), "/");
    assert!(!browser.cookies.contains_key("__Host-via-sign-in"));
    let session = browser.cookies["__Host-via-session"].clone();
    assert!(
        back.cookies_set()
            .iter()
            .any(|cookie| cookie.starts_with("__Host-via-session=")
                && cookie.contains("HttpOnly")
                && cookie.contains("Secure")
                && cookie.contains("SameSite=Lax"))
    );

    let home = browser.get("/").await;
    assert!(home.body.contains("Your identities"));
    assert!(home.body.contains("The ones you chose to show to Lévrier."));
    assert!(home.body.contains("identity__disc--amber"));
    assert!(home.body.contains(">Maison<"));
    // A name is text, whatever it holds; a colour the service does not know
    // is not a class.
    assert!(home.body.contains("&#60;Travail&#62;") || home.body.contains("&lt;Travail&gt;"));
    assert!(!home.body.contains("teal"));
    assert!(home.body.contains("identity__disc--none"));
    assert_eq!(home.header("cache-control"), "no-store");

    let out = browser.post("/logout", Some(PUBLIC_URL)).await;
    assert_eq!(out.status, StatusCode::SEE_OTHER);
    assert!(browser.cookies.is_empty());
    assert!(browser.get("/").await.body.contains("Sign in with brig·id"));

    // The session is over on the service too, not only in this browser.
    browser
        .cookies
        .insert("__Host-via-session".to_owned(), session);
    assert!(browser.get("/").await.body.contains("Sign in with brig·id"));
}

#[tokio::test]
async fn the_pages_follow_the_language_of_the_browser() {
    let (_server, mut browser) = described().await;
    browser.language = "fr-FR,fr;q=0.9,en;q=0.8";

    let invitation = browser.get("/").await;
    assert!(invitation.body.contains(r#"<html lang="fr">"#));
    assert!(invitation.body.contains("Se connecter avec brig·id"));
    assert_eq!(invitation.header("content-language"), "fr");
    assert_eq!(invitation.header("vary"), "Accept-Language");

    browser.sign_in().await;
    let home = browser.get("/").await;
    assert!(home.body.contains("Vos identités"));
    assert!(home.body.contains("Se déconnecter"));
}

#[tokio::test]
async fn a_registered_service_signs_in_with_its_secret() {
    let (_server, mut browser) = registered().await;
    let back = browser.sign_in().await;
    assert_eq!(back.status, StatusCode::SEE_OTHER, "{}", back.body);

    // This server shows one identity at a time, and not its name.
    let home = browser.get("/").await;
    assert!(home.body.contains("one identity at a time"));
    assert!(home.body.contains(">Identity<"));
    assert!(!home.body.contains("The ones you chose"));

    // A registered service publishes nothing about itself.
    assert_eq!(
        browser.get("/oauth-client-metadata.json").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        browser.get("/jwks.json").await.status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn the_service_describes_itself_to_any_server() {
    let (_server, mut browser) = described().await;

    let document = browser.get("/oauth-client-metadata.json").await;
    assert_eq!(document.status, StatusCode::OK);
    assert_eq!(document.header("content-type"), "application/json");
    assert!(
        document.body.len() < 5 * 1024,
        "a server reads 5 KiB at most"
    );
    let document: Value = serde_json::from_str(&document.body).unwrap();
    assert_eq!(
        document,
        json!({
            "client_id": CLIENT_DOCUMENT,
            "client_name": "Lévrier",
            "client_uri": "https://via.example/",
            "application_type": "web",
            "redirect_uris": ["https://via.example/callback"],
            "grant_types": ["authorization_code"],
            "response_types": ["code"],
            "scope": "openid",
            "token_endpoint_auth_method": "private_key_jwt",
            "jwks_uri": "https://via.example/jwks.json",
            "brigid_multi_identity": true,
        })
    );

    let keys: Value = serde_json::from_str(&browser.get("/jwks.json").await.body).unwrap();
    let [key] = &keys["keys"].as_array().unwrap()[..] else {
        panic!("expected one key");
    };
    assert_eq!(key["kty"], "OKP");
    assert_eq!(key["crv"], "Ed25519");
    assert_eq!(key["x"], "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo");
    // Only the public half is published.
    assert!(key.get("d").is_none());
}

#[tokio::test]
async fn an_answer_the_browser_did_not_ask_for_is_refused() {
    let (_server, mut browser) = described().await;

    // Nobody left from this browser.
    let page = browser.get("/callback?code=x&state=y").await;
    assert_eq!(page.status, StatusCode::BAD_REQUEST);
    assert!(page.body.contains("Sign-in did not complete"));
    assert!(page.body.contains("took too long"));

    // Someone left, and the answer of another attempt comes back.
    let back = browser.leave_and_come_back().await;
    let mut other = url::Url::parse(&back).unwrap();
    let pairs: Vec<(String, String)> = other
        .query_pairs()
        .map(|(name, value)| {
            let value = if name == "state" {
                "another".into()
            } else {
                value
            };
            (name.into_owned(), value.into_owned())
        })
        .collect();
    other.query_pairs_mut().clear().extend_pairs(pairs);
    let page = browser.get(other.as_str()).await;
    assert_eq!(page.status, StatusCode::BAD_REQUEST);
    // That attempt is over: the right answer no longer works either.
    assert!(!browser.cookies.contains_key("__Host-via-sign-in"));
    assert_eq!(browser.get(&back).await.status, StatusCode::BAD_REQUEST);
    assert!(!browser.cookies.contains_key("__Host-via-session"));
}

#[tokio::test]
async fn a_code_serves_once() {
    let (_server, mut browser) = described().await;
    let back = browser.leave_and_come_back().await;
    let pending = browser.cookies["__Host-via-sign-in"].clone();
    assert_eq!(browser.get(&back).await.status, StatusCode::SEE_OTHER);

    // The same answer again, with the cookie someone could have kept.
    browser.cookies.clear();
    browser
        .cookies
        .insert("__Host-via-sign-in".to_owned(), pending);
    let again = browser.get(&back).await;
    assert_eq!(again.status, StatusCode::BAD_GATEWAY);
    assert!(again.body.contains("did not answer as expected"));
    assert!(!browser.cookies.contains_key("__Host-via-session"));
}

#[tokio::test]
async fn cancelling_on_the_server_brings_back_to_a_page_that_says_so() {
    let (server, mut browser) = described().await;
    *server.fault.lock().unwrap() = Fault::Denies;
    let page = browser.sign_in().await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body
            .contains("The sign-in was cancelled. Nothing was shared.")
    );
    assert!(page.body.contains(r#"href="/login""#));
    assert!(browser.cookies.is_empty());
}

#[tokio::test]
async fn a_server_that_misbehaves_signs_nobody_in() {
    for fault in [
        Fault::WrongNonce,
        Fault::UnpublishedKey,
        Fault::NoIssuerInAnswer,
    ] {
        let (server, mut browser) = described().await;
        *server.fault.lock().unwrap() = fault;
        let page = browser.sign_in().await;
        assert_eq!(page.status, StatusCode::BAD_GATEWAY);
        assert!(page.body.contains("did not answer as expected"));
        assert!(browser.cookies.is_empty());
        assert!(browser.get("/").await.body.contains("Sign in with brig·id"));
    }
}

#[tokio::test]
async fn a_server_that_cannot_be_reached_is_said_plainly() {
    let via = start_via(&[
        ("VIA_PUBLIC_URL", PUBLIC_URL.to_owned()),
        // Nothing listens on this port.
        ("VIA_ISSUER", "http://127.0.0.1:9".to_owned()),
        ("VIA_DATA_DIR", "/data".to_owned()),
        ("VIA_SIGNING_KEY_FILE", "/run/key.pem".to_owned()),
    ])
    .await;
    let mut browser = Browser::new(&via);
    // The invitation does not need the server.
    assert_eq!(browser.get("/").await.status, StatusCode::OK);
    let page = browser.get("/login").await;
    assert_eq!(page.status, StatusCode::BAD_GATEWAY);
    assert!(page.body.contains("did not answer as expected"));
    assert!(browser.cookies.is_empty());
}

#[tokio::test]
async fn another_site_cannot_sign_someone_out() {
    let (_server, mut browser) = described().await;
    browser.sign_in().await;

    let refused = browser
        .post("/logout", Some("https://elsewhere.example"))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(browser.get("/").await.body.contains("Your identities"));

    // Signing out is never a link.
    assert_eq!(
        browser.get("/logout").await.status,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert!(browser.get("/").await.body.contains("Your identities"));
}

#[tokio::test]
async fn every_answer_says_what_a_browser_may_do_with_it() {
    let (_server, mut browser) = described().await;
    for address in ["/", "/nowhere", "/style.css", "/jwks.json", "/logout"] {
        let page = browser.get(address).await;
        let policy = page.header("content-security-policy");
        assert!(policy.contains("default-src 'none'"), "{address}");
        assert!(policy.contains("frame-ancestors 'none'"), "{address}");
        assert_eq!(
            page.header("x-content-type-options"),
            "nosniff",
            "{address}"
        );
        assert_eq!(page.header("referrer-policy"), "no-referrer", "{address}");
        assert_eq!(page.header("x-robots-tag"), "noindex", "{address}");
        assert_eq!(
            page.header("strict-transport-security"),
            "max-age=31536000",
            "{address}"
        );
    }
}

#[tokio::test]
async fn an_address_that_does_not_exist_says_so() {
    let (_server, mut browser) = described().await;
    let page = browser.get("/nowhere").await;
    assert_eq!(page.status, StatusCode::NOT_FOUND);
    assert!(page.body.contains("Page not found"));
    assert!(page.body.contains(r#"href="/""#));
}

#[tokio::test]
async fn the_stylesheet_is_sent_again_only_when_it_changed() {
    let (_server, mut browser) = described().await;
    let style = browser.get("/style.css").await;
    assert_eq!(style.status, StatusCode::OK);
    assert_eq!(style.header("content-type"), "text/css; charset=utf-8");
    assert!(style.body.contains(".identity__disc--amber"));
    let tag = style.header("etag").to_owned();

    let request = browser
        .http
        .get(browser.local("/style.css"))
        .header(header::IF_NONE_MATCH, tag);
    let again = browser.send(request).await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
    assert!(again.body.is_empty());

    assert_eq!(
        browser.get("/favicon.svg").await.header("content-type"),
        "image/svg+xml"
    );
    assert_eq!(browser.get("/healthz").await.body, "ok");
}
