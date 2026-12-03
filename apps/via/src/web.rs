//! The pages, and the three steps of a sign-in: leave for the brig·id server,
//! come back from it, sign out.

use std::sync::{Arc, LazyLock};
use std::time::{SystemTime, UNIX_EPOCH};

use askama::Template;
use axum::Router;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;

use crate::config::{CALLBACK_PATH, CLIENT_DOCUMENT_PATH, Client, Config, KEYS_PATH};
use crate::i18n::{Language, Texts};
use crate::jwt::Jwk;
use crate::oidc::{Pending, Provider};
use crate::store::{self, Identity, SESSION_SECONDS, Store};

pub const LOGIN_PATH: &str = "/login";
pub const LOGOUT_PATH: &str = "/logout";
pub const STYLE_PATH: &str = "/style.css";
pub const ICON_PATH: &str = "/favicon.svg";
pub const HEALTH_PATH: &str = "/healthz";

const STYLE: &str = include_str!("../assets/style.css");
const ICON: &str = include_str!("../assets/favicon.svg");

/// How long someone has to come back from the brig·id server: as long as
/// that server keeps their request.
const SIGN_IN_SECONDS: i64 = 600;

/// The colours an identity can have in brig·id. Each has a rule of that name
/// in the stylesheet; any other value is shown without a colour.
const COLORS: [&str; 6] = ["amber", "coral", "rose", "violet", "cyan", "green"];

/// The pages load nothing from elsewhere, run no script, and cannot be
/// framed.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

struct App {
    config: Config,
    store: Store,
    provider: Provider,
}

type Shared = State<Arc<App>>;

/// The service, ready to be served.
pub fn router(config: Config, store: Store, provider: Provider) -> Router {
    let secure = config.secure();
    let described = matches!(config.client, Client::Described { .. });
    let mut router = Router::new()
        .route("/", get(home))
        .route(LOGIN_PATH, get(login))
        .route(CALLBACK_PATH, get(callback))
        .route(LOGOUT_PATH, post(logout))
        .route(STYLE_PATH, get(style))
        .route(ICON_PATH, get(icon))
        .route(HEALTH_PATH, get(|| async { "ok" }));
    if described {
        router = router
            .route(CLIENT_DOCUMENT_PATH, get(client_document))
            .route(KEYS_PATH, get(client_keys));
    }
    router
        .fallback(not_found)
        .layer(axum::middleware::map_response(
            move |response: Response| async move { protect(response, secure) },
        ))
        .with_state(Arc::new(App {
            config,
            store,
            provider,
        }))
}

/// Adds to every answer the headers that say what a browser may do with it.
fn protect(mut response: Response, secure: bool) -> Response {
    let headers = response.headers_mut();
    let mut set = |name: HeaderName, value: &'static str| {
        headers.insert(name, HeaderValue::from_static(value));
    };
    set(header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY);
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::X_FRAME_OPTIONS, "DENY");
    // The address someone comes back to holds a code: it is told to no one.
    set(header::REFERRER_POLICY, "no-referrer");
    set(
        HeaderName::from_static("cross-origin-opener-policy"),
        "same-origin",
    );
    set(HeaderName::from_static("x-robots-tag"), "noindex");
    if secure {
        set(header::STRICT_TRANSPORT_SECURITY, "max-age=31536000");
    }
    response
}

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "sign_in.html")]
struct SignInPage<'a> {
    language: Language,
    t: &'a Texts,
    note: String,
}

#[derive(Template)]
#[template(path = "identities.html")]
struct IdentitiesPage<'a> {
    language: Language,
    t: &'a Texts,
    /// Whether the server said what the identities look like.
    named: bool,
    identities: Vec<ShownIdentity>,
}

struct ShownIdentity {
    name: String,
    /// The first letter of the name, drawn in the identity's disc.
    initial: String,
    color: &'static str,
}

#[derive(Template)]
#[template(path = "problem.html")]
struct ProblemPage<'a> {
    language: Language,
    title: &'a str,
    text: &'a str,
    action: &'a str,
    href: &'a str,
}

/// Why a sign-in did not complete, as the person is told.
#[derive(Clone, Copy)]
enum Problem {
    Cancelled,
    Expired,
    Server,
}

fn language(headers: &HeaderMap) -> Language {
    Language::preferred(
        headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok()),
    )
}

fn page(status: StatusCode, language: Language, template: &impl Template) -> Response {
    match template.render() {
        Ok(html) => (
            status,
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CONTENT_LANGUAGE, language.tag()),
                (header::VARY, "Accept-Language"),
                // A page is someone's: it is kept by no cache.
                (header::CACHE_CONTROL, "no-store"),
            ],
            html,
        )
            .into_response(),
        Err(error) => {
            eprintln!("via: a page could not be written: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn problem(status: StatusCode, language: Language, problem: Problem) -> Response {
    let t = language.texts();
    let text = match problem {
        Problem::Cancelled => t.problem_cancelled,
        Problem::Expired => t.problem_expired,
        Problem::Server => t.problem_server,
    };
    page(
        status,
        language,
        &ProblemPage {
            language,
            title: t.problem_title,
            text,
            action: t.try_again,
            href: LOGIN_PATH,
        },
    )
}

async fn not_found(headers: HeaderMap) -> Response {
    let language = language(&headers);
    let t = language.texts();
    page(
        StatusCode::NOT_FOUND,
        language,
        &ProblemPage {
            language,
            title: t.not_found_title,
            text: t.not_found_text,
            action: t.back_home,
            href: "/",
        },
    )
}

/// The identities of whoever is signed in, or the invitation to sign in.
async fn home(State(app): Shared, headers: HeaderMap) -> Response {
    let language = language(&headers);
    let t = language.texts();
    let identities = match cookie(&headers, &session_cookie(&app.config)) {
        Some(token) => {
            let token = token.to_owned();
            match in_store(&app, move |store| store.identities(&token, now())).await {
                Ok(identities) => identities,
                Err(response) => return response,
            }
        }
        None => None,
    };
    let Some(identities) = identities else {
        let server = server_name(app.provider.issuer());
        return page(
            StatusCode::OK,
            language,
            &SignInPage {
                language,
                t,
                note: (t.sign_in_note)(&server),
            },
        );
    };
    page(
        StatusCode::OK,
        language,
        &IdentitiesPage {
            language,
            t,
            named: identities.iter().all(|identity| identity.name.is_some()),
            identities: identities.iter().map(|one| shown(one, t)).collect(),
        },
    )
}

fn shown(identity: &Identity, t: &Texts) -> ShownIdentity {
    let color = identity.color.as_deref().unwrap_or_default();
    ShownIdentity {
        name: identity
            .name
            .clone()
            .unwrap_or_else(|| t.identity_unnamed.to_owned()),
        initial: identity
            .name
            .as_deref()
            .and_then(|name| name.trim().chars().next())
            .map(|first| first.to_uppercase().collect())
            .unwrap_or_default(),
        color: COLORS
            .into_iter()
            .find(|known| *known == color)
            .unwrap_or("none"),
    }
}

/// The host of the brig·id server, as people know it.
fn server_name(issuer: &str) -> String {
    url::Url::parse(issuer)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?;
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            })
        })
        .unwrap_or_else(|| issuer.to_owned())
}

// ---------------------------------------------------------------------------
// Signing in and out
// ---------------------------------------------------------------------------

/// Sends the person to the brig·id server, and leaves in their browser what
/// will tie the answer to this request.
async fn login(State(app): Shared, headers: HeaderMap) -> Response {
    match app.provider.begin().await {
        Ok((address, pending)) => {
            let value = format!("{}.{}.{}", pending.state, pending.nonce, pending.verifier);
            (
                StatusCode::SEE_OTHER,
                [
                    (header::LOCATION, String::from(address)),
                    (
                        header::SET_COOKIE,
                        set_cookie(
                            &app.config,
                            &pending_cookie(&app.config),
                            &value,
                            SIGN_IN_SECONDS,
                        ),
                    ),
                    (header::CACHE_CONTROL, "no-store".to_owned()),
                ],
            )
                .into_response()
        }
        Err(error) => {
            eprintln!("via: sign-in could not start: {error}");
            problem(StatusCode::BAD_GATEWAY, language(&headers), Problem::Server)
        }
    }
}

/// What the brig·id server adds to the address it sends people back to.
#[derive(Deserialize)]
struct Answer {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    iss: Option<String>,
}

/// The person comes back: the code is exchanged, and a session starts.
async fn callback(
    State(app): Shared,
    headers: HeaderMap,
    Query(answer): Query<Answer>,
) -> Response {
    let language = language(&headers);
    let name = pending_cookie(&app.config);
    // Whatever follows, this attempt is over: its cookie goes.
    let fail = |status: StatusCode, why: Problem| {
        let mut response = problem(status, language, why);
        append_cookie(&mut response, &set_cookie(&app.config, &name, "", 0));
        response
    };

    // An answer this browser did not ask for is not looked at any further.
    let pending = cookie(&headers, &name).and_then(read_pending);
    let Some(pending) = pending.filter(|pending| {
        answer
            .state
            .as_deref()
            .is_some_and(|state| same(state, &pending.state))
    }) else {
        return fail(StatusCode::BAD_REQUEST, Problem::Expired);
    };
    // RFC 9207: the answer names the server it comes from.
    if answer.iss.as_deref() != Some(app.provider.issuer()) {
        eprintln!("via: an answer came back without the name of the brig·id server");
        return fail(StatusCode::BAD_GATEWAY, Problem::Server);
    }
    if let Some(error) = &answer.error {
        if error == "access_denied" {
            return fail(StatusCode::OK, Problem::Cancelled);
        }
        let known = error.chars().all(|c| c.is_ascii_lowercase() || c == '_');
        eprintln!(
            "via: the brig·id server answered with an error: {}",
            if known { error } else { "(unreadable)" }
        );
        return fail(StatusCode::BAD_GATEWAY, Problem::Server);
    }
    let Some(code) = &answer.code else {
        return fail(StatusCode::BAD_REQUEST, Problem::Expired);
    };

    let signed_in = match app.provider.finish(&pending, code, now()).await {
        Ok(signed_in) => signed_in,
        Err(error) => {
            eprintln!("via: sign-in could not complete: {error}");
            return fail(StatusCode::BAD_GATEWAY, Problem::Server);
        }
    };
    let issuer = app.provider.issuer().to_owned();
    let session = in_store(&app, move |store| {
        store.sign_in(&issuer, &signed_in.subject, &signed_in.identities, now())
    })
    .await;
    let session = match session {
        Ok(session) => session,
        Err(response) => return response,
    };

    let mut response = (
        StatusCode::SEE_OTHER,
        [(header::LOCATION, "/"), (header::CACHE_CONTROL, "no-store")],
    )
        .into_response();
    append_cookie(&mut response, &set_cookie(&app.config, &name, "", 0));
    append_cookie(
        &mut response,
        &set_cookie(
            &app.config,
            &session_cookie(&app.config),
            &session,
            SESSION_SECONDS,
        ),
    );
    response
}

/// Ends the session of this browser.
async fn logout(State(app): Shared, headers: HeaderMap) -> Response {
    // A form on another site must not be able to sign someone out. The
    // session cookie is not sent with such a request; a browser that says
    // where the request comes from is believed too.
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok());
    if origin.is_some_and(|origin| origin != app.config.public_url.origin().ascii_serialization()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let name = session_cookie(&app.config);
    if let Some(token) = cookie(&headers, &name) {
        let token = token.to_owned();
        if let Err(response) = in_store(&app, move |store| store.sign_out(&token)).await {
            return response;
        }
    }
    let mut response = (
        StatusCode::SEE_OTHER,
        [(header::LOCATION, "/"), (header::CACHE_CONTROL, "no-store")],
    )
        .into_response();
    append_cookie(&mut response, &set_cookie(&app.config, &name, "", 0));
    response
}

/// Runs `work` on the database, away from the threads that answer requests.
async fn in_store<T: Send + 'static>(
    app: &Arc<App>,
    work: impl FnOnce(&Store) -> store::Result<T> + Send + 'static,
) -> Result<T, Response> {
    let app = Arc::clone(app);
    let result = tokio::task::spawn_blocking(move || work(&app.store)).await;
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => {
            eprintln!("via: the database failed: {error}");
            Err(StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(error) => {
            eprintln!("via: the database task failed: {error}");
            Err(StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or_default()
}

/// Compares two secrets without telling, by the time it takes, where they
/// differ.
fn same(left: &str, right: &str) -> bool {
    left.as_bytes().ct_eq(right.as_bytes()).into()
}

// ---------------------------------------------------------------------------
// Cookies
// ---------------------------------------------------------------------------

// On https a cookie carries the `__Host-` prefix: the browser then refuses it
// from anything but this exact host over https, so no other subdomain can
// plant one.

fn session_cookie(config: &Config) -> String {
    cookie_name(config, "via-session")
}

fn pending_cookie(config: &Config) -> String {
    cookie_name(config, "via-sign-in")
}

fn cookie_name(config: &Config, name: &str) -> String {
    if config.secure() {
        format!("__Host-{name}")
    } else {
        name.to_owned()
    }
}

/// The value of the cookie `name` in a request.
fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

/// A cookie no script can read, sent when someone arrives by a link (they
/// come back from the brig·id server that way) but never with a request
/// another site makes. A lifetime of zero removes it.
fn set_cookie(config: &Config, name: &str, value: &str, seconds: i64) -> String {
    let secure = if config.secure() { "; Secure" } else { "" };
    format!("{name}={value}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Lax{secure}")
}

fn append_cookie(response: &mut Response, cookie: &str) {
    if let Ok(value) = HeaderValue::from_str(cookie) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
}

fn read_pending(value: &str) -> Option<Pending> {
    let mut parts = value.split('.');
    let (Some(state), Some(nonce), Some(verifier), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    Some(Pending {
        state: state.to_owned(),
        nonce: nonce.to_owned(),
        verifier: verifier.to_owned(),
    })
}

// ---------------------------------------------------------------------------
// What the service publishes
// ---------------------------------------------------------------------------

/// The document that describes this service to any brig·id server (OAuth
/// Client ID Metadata Document, with the fields brig·id adds). Its address
/// is the service's identifier.
async fn client_document(State(app): Shared) -> Response {
    let document = serde_json::json!({
        "client_id": app.config.client_id(),
        "client_name": "Lévrier",
        "client_uri": app.config.url("/"),
        "application_type": "web",
        "redirect_uris": [app.config.redirect_uri()],
        "grant_types": ["authorization_code"],
        "response_types": ["code"],
        "scope": "openid",
        "token_endpoint_auth_method": "private_key_jwt",
        "jwks_uri": app.config.url(KEYS_PATH),
        "brigid_multi_identity": true,
    });
    published(&document)
}

/// The public half of the key the service proves who it is with.
async fn client_keys(State(app): Shared) -> Response {
    let Client::Described { key } = &app.config.client else {
        return StatusCode::NOT_FOUND.into_response();
    };
    published(&serde_json::json!({ "keys": [Jwk::of(key)] }))
}

fn published(document: &serde_json::Value) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        document.to_string(),
    )
        .into_response()
}

async fn style(headers: HeaderMap) -> Response {
    static TAG: LazyLock<String> = LazyLock::new(|| tag(STYLE));
    asset(&headers, "text/css; charset=utf-8", STYLE, &TAG)
}

async fn icon(headers: HeaderMap) -> Response {
    static TAG: LazyLock<String> = LazyLock::new(|| tag(ICON));
    asset(&headers, "image/svg+xml", ICON, &TAG)
}

fn tag(content: &str) -> String {
    format!(
        "\"{}\"",
        URL_SAFE_NO_PAD.encode(&Sha256::digest(content)[..12])
    )
}

/// A file of the service. The browser keeps it but asks each time whether it
/// changed, so a new version is seen at once.
fn asset(headers: &HeaderMap, kind: &'static str, content: &'static str, tag: &str) -> Response {
    let caching = [
        (header::ETAG, tag.to_owned()),
        (header::CACHE_CONTROL, "no-cache".to_owned()),
    ];
    let unchanged = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == tag);
    if unchanged {
        return (StatusCode::NOT_MODIFIED, caching).into_response();
    }
    (caching, [(header::CONTENT_TYPE, kind)], content).into_response()
}
