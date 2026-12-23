//! API server basics: [`ApiMode`], a router built from `SITE.api`, problem+json errors and
//! `/api/health` (plan §15.2–15.6).
//!
//! Handlers take [`http`] types only, so they run in native tests; `serve` (wasm32) is the thin
//! `worker` adapter.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build | worker | native**

mod abuse;
#[cfg(feature = "accounts")]
mod accounts;
mod enquiry;
#[cfg(feature = "accounts")]
mod moderation;
#[cfg(feature = "accounts")]
mod profiles;
mod publish;
#[cfg(feature = "accounts")]
mod uploads;

use std::{future::Future, pin::Pin};

use http::{HeaderValue, StatusCode, header};

use crate::SiteError;
use crate::manifest::{ApiRoute, Auth, Method, SiteManifest, Trust};

/// Records why a request failed for whoever runs the site. The visitor is told only that it did,
/// so a store that logs nothing itself still leaves its cause here.
fn log_failure(what: &str, why: &SiteError) {
    #[cfg(target_arch = "wasm32")]
    worker::console_error!("{what}: {why}");
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{what}: {why}");
}

/// A request as handlers see it.
pub type Request = http::Request<Vec<u8>>;
/// A response as handlers return it.
pub type Response = http::Response<Vec<u8>>;

/// Path of the health report, answered in every mode.
pub const HEALTH_PATH: &str = "/api/health";

/// Longest accepted `Idempotency-Key`.
const IDEMPOTENCY_MAX: usize = 100;

/// How the API treats side effects (§15.3).
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiMode {
    /// Production bindings and real effects.
    Live,
    /// Preview-only bindings and recording fakes.
    Preview,
    /// No handlers run.
    Off,
}

impl ApiMode {
    /// Reads the `API_MODE` variable. Missing or unknown means [`ApiMode::Off`] (fail closed).
    #[must_use]
    pub fn from_var(value: Option<&str>) -> Self {
        match value {
            Some("live") => Self::Live,
            Some("preview") => Self::Preview,
            _ => Self::Off,
        }
    }

    /// The `API_MODE` spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Preview => "preview",
            Self::Off => "off",
        }
    }
}

/// The one error type of the API, written as RFC 9457 problem+json.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// HTTP status.
    pub status: StatusCode,
    /// What went wrong, safe to show the caller.
    pub detail: String,
}

impl Problem {
    /// A problem with this status and caller-safe detail.
    #[must_use]
    pub fn new(status: StatusCode, detail: impl Into<String>) -> Self {
        Self {
            status,
            detail: detail.into(),
        }
    }

    /// The problem+json response.
    #[must_use]
    pub fn into_response(self) -> Response {
        let body = serde_json::json!({
            "type": "about:blank",
            "title": self.status.canonical_reason().unwrap_or("Error"),
            "status": self.status.as_u16(),
            "detail": self.detail,
        });
        respond(self.status, "application/problem+json", &body)
    }

    /// The same error as a small page.
    #[must_use]
    pub fn into_page(self) -> Response {
        let title = self.status.canonical_reason().unwrap_or("Error");
        let detail = escape(&self.detail);
        let mut response = html(
            title,
            &format!("<p>{detail}</p><p>Use your browser's back button to try again.</p>"),
        );
        *response.status_mut() = self.status;
        response
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

/// A minimal page; `title` and `body` must already be safe HTML.
fn html(title: &str, body: &str) -> Response {
    let page = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\">\
         <title>{title}</title><main><h1>{title}</h1>{body}</main></html>"
    );
    let mut response = Response::new(page.into_bytes());
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// A JSON response with `Cache-Control: no-store`.
#[must_use]
pub fn json(status: StatusCode, body: &serde_json::Value) -> Response {
    respond(status, "application/json", body)
}

fn respond(status: StatusCode, content_type: &'static str, body: &serde_json::Value) -> Response {
    let mut response = Response::new(body.to_string().into_bytes());
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Who a [`Auth::Session`] request comes from. Handlers read it from the request's
/// extensions.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedIn {
    /// The account's id.
    pub user: String,
    /// The account's handle.
    pub handle: String,
    /// The public id of this session, not its secret.
    pub session: String,
}

/// Recognises signed-in visitors.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub trait Sessions {
    /// The account behind this request's cookie, if it has a live session.
    fn signed_in<'a>(
        &'a self,
        request: &'a Request,
    ) -> LocalFuture<'a, Result<Option<SignedIn>, Problem>>;
}

type AdminCheck = Box<dyn Fn(&Request) -> bool>;
type Handler = Box<dyn Fn(Request) -> Pin<Box<dyn Future<Output = Result<Response, Problem>>>>>;

/// Dispatches requests to the handlers of the routes registered in `SITE.api`.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub struct Router {
    routes: &'static [ApiRoute],
    mode: ApiMode,
    handlers: Vec<(&'static str, Handler)>,
    admin: Option<AdminCheck>,
    limiter: Option<Box<dyn RateLimit>>,
    replays: Option<Box<dyn Replays>>,
    sessions: Option<Box<dyn Sessions>>,
    served: Vec<(&'static str, Box<dyn PublishStore>)>,
}

impl Router {
    /// A router over `site.api` with no handlers yet.
    #[must_use]
    pub fn new(site: &SiteManifest, mode: ApiMode) -> Self {
        Self {
            routes: site.api,
            mode,
            handlers: Vec::new(),
            admin: None,
            limiter: None,
            replays: None,
            sessions: None,
            served: Vec::new(),
        }
    }

    /// Serves published files (`GET` and `HEAD`) under `prefix`, such as `"/u/"`, from `store`:
    /// the generic route of plan §15.9, with no logic and no database. It is not in
    /// `SITE.api`; point the Worker's `run_worker_first` at the prefix. Paths outside the
    /// plain character set answer 404. Published files are served in every [`ApiMode`].
    // shortcut: a short `max-age` instead of a purge when a file changes; upgrade to the
    // Cache API purge when a site's traffic makes the origin reads matter.
    #[must_use]
    ///
    /// # Panics
    /// If a route of `SITE.api` lies under `prefix`: this route would answer before it.
    pub fn serve(mut self, prefix: &'static str, store: impl PublishStore + 'static) -> Self {
        assert!(
            self.routes.iter().all(|r| !r.path.starts_with(prefix)),
            "an API route lies under the served prefix {prefix}"
        );
        self.served.push((prefix, Box::new(store)));
        self
    }

    async fn serve_published(&self, request: &Request) -> Option<Result<Response, Problem>> {
        let path = request.uri().path();
        let (_, store) = self
            .served
            .iter()
            .find(|(prefix, _)| path.starts_with(prefix))?;
        let head = request.method() == http::Method::HEAD;
        if !head && request.method() != http::Method::GET {
            return Some(Err(Problem::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "Method not allowed here.",
            )));
        }
        let missing = || Problem::new(StatusCode::NOT_FOUND, "Nothing is published here.");
        if !publish::safe_path(path) {
            return Some(Err(missing()));
        }
        let found = match store.get(path).await {
            Ok(Some(found)) => found,
            Ok(None) => return Some(Err(missing())),
            Err(error) => {
                // The store's own message may name internals; visitors get a fixed one.
                log_failure("published files", &error);
                return Some(Err(Problem::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Published files are unavailable. Try again shortly.",
                )));
            }
        };
        let mut response = Response::new(if head { Vec::new() } else { found.body });
        let headers = response.headers_mut();
        // A stored content type is ours, but a header value can still be refused.
        if let Ok(value) = HeaderValue::from_str(&found.content_type) {
            headers.insert(header::CONTENT_TYPE, value);
        }
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=60"),
        );
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        Some(Ok(response))
    }

    /// Sets the handler of the route with this [`ApiRoute::id`]. An id that is not in
    /// `SITE.api` is never called: only registered routes are served.
    #[must_use]
    pub fn on<F, Fut>(mut self, id: &'static str, handler: F) -> Self
    where
        F: Fn(Request) -> Fut + 'static,
        Fut: Future<Output = Result<Response, Problem>> + 'static,
    {
        self.handlers
            .push((id, Box::new(move |request| Box::pin(handler(request)))));
        self
    }

    /// How [`Auth::Admin`] routes recognise staff. Without it they refuse everyone: a header
    /// alone can be forged where Cloudflare Access is not in front of the Worker.
    #[must_use]
    pub fn admin(mut self, check: impl Fn(&Request) -> bool + 'static) -> Self {
        self.admin = Some(Box::new(check));
        self
    }

    /// Applies each route's `Limit::per_minute`, per client address. Live refuses requests
    /// without a limiter.
    #[must_use]
    pub fn rate_limit(mut self, limiter: impl RateLimit + 'static) -> Self {
        self.limiter = Some(Box::new(limiter));
        self
    }

    /// Honours `Idempotency-Key` on state-changing routes.
    #[must_use]
    pub fn replays(mut self, store: impl Replays + 'static) -> Self {
        self.replays = Some(Box::new(store));
        self
    }

    /// How [`Auth::Session`] routes recognise visitors. Without it they refuse everyone.
    #[must_use]
    pub fn sessions(mut self, sessions: impl Sessions + 'static) -> Self {
        self.sessions = Some(Box::new(sessions));
        self
    }

    /// Answers one request.
    pub async fn handle(&self, request: Request) -> Response {
        // A plain `<form>` post (no wasm) asks for a page, so errors must be readable (§15.5).
        let page = request
            .headers()
            .get(header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|accept| accept.contains("text/html"));
        self.dispatch(request).await.unwrap_or_else(|problem| {
            if page {
                problem.into_page()
            } else {
                problem.into_response()
            }
        })
    }

    async fn dispatch(&self, mut request: Request) -> Result<Response, Problem> {
        let path = request.uri().path();
        if path == HEALTH_PATH && request.method() == http::Method::GET {
            return Ok(self.health());
        }
        // Published files are not the API: they are served in every mode.
        if let Some(answer) = self.serve_published(&request).await {
            return answer;
        }
        if self.mode == ApiMode::Off {
            return Err(Problem::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "The API is not available in this deployment.",
            ));
        }
        let path = request.uri().path();
        let mut on_path = self.routes.iter().filter(|r| r.path == path).peekable();
        if on_path.peek().is_none() {
            return Err(Problem::new(StatusCode::NOT_FOUND, "No such route."));
        }
        let route = on_path
            .find(|r| method_name(r.method) == request.method().as_str())
            .ok_or_else(|| {
                Problem::new(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed here.")
            })?;

        // Webhooks verify the sender's signature instead (§15.6). A cookie is sent by the
        // browser itself, so a session route is checked whatever else it says.
        if route.method != Method::Get
            && (route.auth == Auth::Session || !route.why.contains(&Trust::Inbound))
            && !same_origin(&request)
        {
            return Err(Problem::new(
                StatusCode::FORBIDDEN,
                "Cross-origin requests are not accepted.",
            ));
        }
        match route.auth {
            // Sessions are looked up after the rate limit: it costs a database read.
            Auth::Public | Auth::Session => {}
            Auth::Admin => {
                if !self.admin.as_ref().is_some_and(|check| check(&request)) {
                    return Err(Problem::new(StatusCode::FORBIDDEN, "Staff only."));
                }
            }
        }
        if request.body().len() > route.limit.body_kb as usize * 1024 {
            return Err(Problem::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "The request body is too large.",
            ));
        }

        let ip = client_ip(&request).unwrap_or("unknown");
        match &self.limiter {
            Some(limiter) => {
                let key = format!("{}|{ip}", route.id);
                within(limiter.allow(&key, route.limit.per_minute).await)?;
            }
            None if self.mode == ApiMode::Live => return Err(not_configured()),
            None => {}
        }

        let mut who = String::new();
        if route.auth == Auth::Session {
            let signed_in = match &self.sessions {
                Some(sessions) => sessions.signed_in(&request).await?,
                None => None,
            };
            let signed_in = signed_in
                .ok_or_else(|| Problem::new(StatusCode::UNAUTHORIZED, "Sign in first."))?;
            who.clone_from(&signed_in.user);
            // The same rate again per account, so one account can't spread over addresses.
            if let Some(limiter) = &self.limiter {
                let key = format!("{}|account:{who}", route.id);
                within(limiter.allow(&key, route.limit.per_minute).await)?;
            }
            request.extensions_mut().insert(signed_in);
        }
        // Borrowed again: the request has just been changed.
        let ip = client_ip(&request).unwrap_or("unknown");

        let (_, handler) = self
            .handlers
            .iter()
            .find(|(id, _)| *id == route.id)
            .ok_or_else(|| {
                Problem::new(StatusCode::NOT_IMPLEMENTED, "This route has no handler.")
            })?;

        // Scoped to route and address, so one caller can't read another's answer.
        let replay = match request.headers().get("idempotency-key") {
            Some(key) if route.method != Method::Get => {
                let key = key
                    .to_str()
                    .ok()
                    .filter(|k| (1..=IDEMPOTENCY_MAX).contains(&k.len()))
                    .ok_or_else(|| {
                        Problem::new(StatusCode::BAD_REQUEST, "Invalid Idempotency-Key.")
                    })?;
                self.replays
                    .as_ref()
                    .map(|store| (store, format!("idem:{}|{ip}|{who}|{key}", route.id)))
            }
            _ => None,
        };
        let Some((store, key)) = replay else {
            return handler(request).await;
        };
        match store.claim(&key).await {
            Claim::New => {}
            Claim::Pending => {
                return Err(Problem::new(
                    StatusCode::CONFLICT,
                    "That request is already being handled.",
                ));
            }
            Claim::Done(stored) => return Ok(replayed(stored)),
        }
        let result = handler(request).await;
        let keep = result
            .as_ref()
            .ok()
            // A stored answer has no cookie, so replaying a sign-in would not sign in.
            .filter(|r| r.status().is_success() && !r.headers().contains_key(header::SET_COOKIE))
            .map(|r| Stored {
                status: r.status().as_u16(),
                content_type: r
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_string(),
                body: String::from_utf8_lossy(r.body()).into_owned(),
            });
        store.finish(&key, keep).await;
        result
    }

    fn health(&self) -> Response {
        let routes: Vec<_> = self
            .routes
            .iter()
            .map(|route| {
                let status = if self.mode == ApiMode::Off {
                    "off"
                } else if self.handlers.iter().any(|(id, _)| *id == route.id) {
                    "ok"
                } else {
                    "missing"
                };
                serde_json::json!({
                    "id": route.id,
                    "method": method_name(route.method),
                    "path": route.path,
                    "status": status,
                })
            })
            .collect();
        json(
            StatusCode::OK,
            &serde_json::json!({ "mode": self.mode.as_str(), "routes": routes }),
        )
    }
}

/// What a rate limiter's answer means for the request.
fn within(allowed: Option<bool>) -> Result<(), Problem> {
    match allowed {
        Some(true) => Ok(()),
        Some(false) => Err(Problem::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many requests. Please wait a minute.",
        )),
        None => Err(not_configured()),
    }
}

fn not_configured() -> Problem {
    Problem::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "This is not available right now. Please contact us directly.",
    )
}

/// The visitor's address as Cloudflare reports it.
pub(crate) fn client_ip(request: &Request) -> Option<&str> {
    request.headers().get("cf-connecting-ip")?.to_str().ok()
}

fn replayed(stored: Stored) -> Response {
    let mut response = Response::new(stored.body.into_bytes());
    *response.status_mut() = StatusCode::from_u16(stored.status).unwrap_or(StatusCode::OK);
    let headers = response.headers_mut();
    if let Ok(content_type) = HeaderValue::from_str(&stored.content_type) {
        headers.insert(header::CONTENT_TYPE, content_type);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

const fn method_name(method: Method) -> &'static str {
    match method {
        Method::Get => "GET",
        Method::Post => "POST",
        Method::Put => "PUT",
        Method::Delete => "DELETE",
    }
}

/// Whether the request carries `Authorization: Bearer <key>`, compared in constant time.
/// An empty key matches nothing.
#[must_use]
pub fn has_bearer(request: &Request, key: &str) -> bool {
    let given = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.as_bytes().strip_prefix(b"Bearer "))
        .unwrap_or_default();
    !key.is_empty()
        && given.len() == key.len()
        && given
            .iter()
            .zip(key.bytes())
            .fold(0, |d, (a, b)| d | (a ^ b))
            == 0
}

/// Whether `Origin` names the host the request was sent to (so previews work too).
fn same_origin(request: &Request) -> bool {
    let host = request
        .uri()
        .authority()
        .map(|a| a.as_str())
        .or_else(|| request.headers().get(header::HOST)?.to_str().ok());
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|o| o.to_str().ok())
        .and_then(|o| o.split_once("://"));
    // A plain-HTTP page must not write to the HTTPS site of the same name.
    let https = request.uri().scheme_str() == Some("https");
    matches!(
        (host, origin),
        (Some(host), Some((scheme, origin)))
            if host.eq_ignore_ascii_case(origin) && (!https || scheme.eq_ignore_ascii_case("https"))
    )
}

#[cfg(target_arch = "wasm32")]
mod adapter {
    use http::StatusCode;
    use worker::{Env, HttpRequest, HttpResponse};

    use super::{Problem, Response, Router};

    /// Answers a `#[event(fetch, respond_with_errors)]` request with this router.
    ///
    /// **Stability: Experimental** · **Contexts: worker**
    pub async fn serve(router: &Router, request: HttpRequest) -> worker::Result<HttpResponse> {
        let (parts, body) = request.into_parts();
        // The largest body any route takes: stop reading beyond it.
        let cap = router
            .routes
            .iter()
            .map(|r| r.limit.body_kb as usize * 1024)
            .max()
            .unwrap_or(0);
        let response = match read(body, cap).await? {
            Some(bytes) => router.handle(http::Request::from_parts(parts, bytes)).await,
            None => Problem::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "The request body is too large.",
            )
            .into_response(),
        };
        into_worker(response)
    }

    /// `API_MODE` of this environment.
    #[must_use]
    pub fn mode(env: &Env) -> super::ApiMode {
        let var = env.var("API_MODE").ok().map(|v| v.to_string());
        super::ApiMode::from_var(var.as_deref())
    }

    async fn read(body: worker::Body, cap: usize) -> worker::Result<Option<Vec<u8>>> {
        use futures_util::StreamExt as _;
        use http_body_util::BodyExt as _;

        let mut stream = body.into_data_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            if bytes.len() + chunk.len() > cap {
                return Ok(None);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(Some(bytes))
    }

    fn into_worker(response: Response) -> worker::Result<HttpResponse> {
        let (parts, bytes) = response.into_parts();
        let body = worker::Body::from_stream(futures_util::stream::once(async move {
            Ok::<_, worker::Error>(bytes)
        }))?;
        Ok(http::Response::from_parts(parts, body))
    }
}
#[cfg(target_arch = "wasm32")]
pub use adapter::{mode, serve};

pub use abuse::{
    Claim, LocalFuture, MemoryReplays, RateLimit, Replays, Stored, TURNSTILE_TEST_SITEKEY,
    Turnstile,
};
#[cfg(target_arch = "wasm32")]
pub use abuse::{CloudflareRateLimit, CloudflareTurnstile, KvReplays};
#[cfg(all(feature = "accounts", target_arch = "wasm32"))]
pub use accounts::D1Accounts;
#[cfg(feature = "accounts")]
pub use accounts::{
    ACCOUNTS_SCHEMA, Account, AccountStore, DELETE_ACCOUNT, END_SESSION, EXPORT, LINK_FINISH,
    LINK_START, ME, MemoryAccounts, Passkeys, REGISTER_FINISH, REGISTER_START, SESSIONS,
    SIGN_IN_FINISH, SIGN_IN_START, SIGN_OUT, Session, User, UserData,
};
pub use enquiry::{
    ByMode, Email, Enquiry, EnquiryConfig, Mailer, MemoryOutbox, OUTBOX_ROUTE, Outbox,
    PreviewMailer, enquiry, outbox,
};
#[cfg(target_arch = "wasm32")]
pub use enquiry::{CloudflareMailer, KvOutbox};
#[cfg(all(feature = "accounts", target_arch = "wasm32"))]
pub use moderation::D1Moderation;
#[cfg(feature = "accounts")]
pub use moderation::{
    BLOCK, MUTE, MemoryModeration, Moderation, ModerationStore, Outcome, QUEUE, RELATIONS, REPORT,
    RESOLVE, Relation, Report, UNBLOCK, UNMUTE,
};
#[cfg(all(feature = "accounts", target_arch = "wasm32"))]
pub use profiles::D1Profiles;
#[cfg(feature = "accounts")]
pub use profiles::{
    MemoryProfiles, PROFILE_EDIT, PROFILES_REPUBLISH, Profile, ProfileStore, Profiles,
};
#[cfg(target_arch = "wasm32")]
pub use publish::R2Published;
pub use publish::{MemoryPublished, PageFields, PublishStore, Published, fill, safe_path};
#[cfg(feature = "accounts")]
pub use uploads::{
    Image, Kind, Limits, UPLOAD, Uploads, check as check_image, sniff as sniff_image,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Effect, Limit};

    const fn route(
        id: &'static str,
        method: Method,
        path: &'static str,
        auth: Auth,
        why: &'static [Trust],
    ) -> ApiRoute {
        ApiRoute {
            id,
            method,
            path,
            why,
            auth,
            effects: &[Effect::Email],
            limit: Limit {
                per_minute: 5,
                body_kb: 1,
            },
        }
    }

    const SITE: SiteManifest = SiteManifest {
        api: &[
            route(
                "enquiry",
                Method::Post,
                "/api/v1/enquiry",
                Auth::Public,
                &[Trust::Secret],
            ),
            route(
                "hook",
                Method::Post,
                "/api/v1/hook",
                Auth::Public,
                &[Trust::Inbound],
            ),
            route(
                "me",
                Method::Get,
                "/api/v1/me",
                Auth::Session,
                &[Trust::Private],
            ),
            route(
                "admin",
                Method::Get,
                "/api/v1/admin",
                Auth::Admin,
                &[Trust::Private],
            ),
        ],
        ..SiteManifest::DEFAULTS
    };

    fn router(mode: ApiMode) -> Router {
        let ok = |request: Request| async move {
            Ok(json(
                StatusCode::OK,
                &serde_json::json!({ "n": request.body().len() }),
            ))
        };
        Router::new(&SITE, mode)
            .on("enquiry", ok)
            .on("hook", ok)
            .on("me", ok)
            .on("admin", ok)
    }

    fn send(
        mode: ApiMode,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        len: usize,
    ) -> Response {
        let mut request = http::Request::builder()
            .method(method)
            .uri(format!("https://example.test{path}"));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(vec![b'a'; len]).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(router(mode).handle(request))
    }

    const SAME: &[(&str, &str)] = &[("origin", "https://example.test")];

    fn status(method: &str, path: &str, headers: &[(&str, &str)], len: usize) -> u16 {
        send(ApiMode::Preview, method, path, headers, len)
            .status()
            .as_u16()
    }

    #[test]
    fn mode_fails_closed() {
        assert_eq!(ApiMode::from_var(Some("live")), ApiMode::Live);
        assert_eq!(ApiMode::from_var(Some("preview")), ApiMode::Preview);
        for value in [None, Some(""), Some("LIVE"), Some("prod")] {
            assert_eq!(ApiMode::from_var(value), ApiMode::Off);
        }
    }

    #[test]
    fn dispatch() {
        assert_eq!(status("POST", "/api/v1/enquiry", SAME, 10), 200);
        assert_eq!(status("GET", "/api/v1/enquiry", SAME, 0), 405);
        assert_eq!(status("POST", "/api/v1/nope", SAME, 0), 404);
        assert_eq!(status("POST", "/api/v1/enquiry", SAME, 1025), 413);
    }

    #[test]
    fn origin_is_checked_except_for_webhooks() {
        assert_eq!(status("POST", "/api/v1/enquiry", &[], 0), 403);
        for origin in [
            "https://evil.test",
            "https://example.test.evil.test",
            // The same host over plain HTTP.
            "http://example.test",
            "null",
        ] {
            assert_eq!(
                status("POST", "/api/v1/enquiry", &[("origin", origin)], 0),
                403
            );
        }
        assert_eq!(status("POST", "/api/v1/hook", &[], 0), 200);
    }

    #[test]
    fn auth_fails_closed() {
        assert_eq!(status("GET", "/api/v1/me", &[], 0), 401);
        assert_eq!(status("GET", "/api/v1/admin", &[], 0), 403);
        let spoofed = &[("cf-access-jwt-assertion", "token")];
        assert_eq!(status("GET", "/api/v1/admin", spoofed, 0), 403);
    }

    #[test]
    fn bearer_key() {
        let with = |value: &str| {
            let request = http::Request::get("/")
                .header("authorization", value)
                .body(Vec::new())
                .unwrap();
            has_bearer(&request, "s3cret")
        };
        assert!(with("Bearer s3cret"));
        assert!(!with("Bearer s3cre") && !with("Bearer s3cres") && !with("s3cret"));
        let empty = http::Request::get("/")
            .header("authorization", "Bearer ")
            .body(Vec::new())
            .unwrap();
        assert!(!has_bearer(&empty, ""));
    }

    /// Allows this many requests in all.
    struct Quota(std::cell::Cell<u32>);

    impl RateLimit for Quota {
        fn allow<'a>(&'a self, _: &'a str, _: u32) -> LocalFuture<'a, Option<bool>> {
            let left = self.0.get();
            self.0.set(left.saturating_sub(1));
            Box::pin(async move { Some(left > 0) })
        }
    }

    fn enquiry_request(key: &str) -> Request {
        http::Request::post("https://example.test/api/v1/enquiry")
            .header("origin", "https://example.test")
            .header("idempotency-key", key)
            .body(Vec::new())
            .unwrap()
    }

    fn block<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn rate_limit_refuses_and_live_needs_one() {
        let limited = router(ApiMode::Preview).rate_limit(Quota(1.into()));
        let status = |r: &Router| block(r.handle(enquiry_request("a"))).status().as_u16();
        assert_eq!(status(&limited), 200);
        assert_eq!(status(&limited), 429);
        assert_eq!(status(&router(ApiMode::Live)), 503);
        assert_eq!(
            status(&router(ApiMode::Live).rate_limit(Quota(1.into()))),
            200
        );
    }

    /// Everyone is `ann`.
    struct Ann;

    impl Sessions for Ann {
        fn signed_in<'a>(
            &'a self,
            _: &'a Request,
        ) -> LocalFuture<'a, Result<Option<SignedIn>, Problem>> {
            Box::pin(async {
                Ok(Some(SignedIn {
                    user: "ann".into(),
                    handle: "ann".into(),
                    session: "s".into(),
                }))
            })
        }
    }

    /// Allows one request per key.
    #[derive(Default)]
    struct Once(std::cell::RefCell<std::collections::HashSet<String>>);

    impl RateLimit for Once {
        fn allow<'a>(&'a self, key: &'a str, _: u32) -> LocalFuture<'a, Option<bool>> {
            let new = self.0.borrow_mut().insert(key.to_string());
            Box::pin(async move { Some(new) })
        }
    }

    #[test]
    fn an_account_is_limited_across_addresses() {
        let router = Router::new(&SITE, ApiMode::Preview)
            .sessions(Ann)
            .rate_limit(Once::default())
            .on("me", |_| async {
                Ok(json(StatusCode::OK, &serde_json::json!({})))
            });
        let from = |ip: &str| {
            let request = http::Request::get("https://example.test/api/v1/me")
                .header("origin", "https://example.test")
                .header("cf-connecting-ip", ip)
                .body(Vec::new())
                .unwrap();
            block(router.handle(request)).status().as_u16()
        };
        assert_eq!(from("192.0.2.1"), 200);
        assert_eq!(from("192.0.2.2"), 429);
    }

    #[test]
    fn a_repeated_key_acts_once_and_a_failure_can_be_retried() {
        let runs = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = runs.clone();
        let router = Router::new(&SITE, ApiMode::Preview)
            .replays(MemoryReplays::default())
            .on("enquiry", move |_| {
                let n = counted.replace(counted.get() + 1);
                async move {
                    if n == 0 {
                        return Err(Problem::new(StatusCode::SERVICE_UNAVAILABLE, "down"));
                    }
                    Ok(json(StatusCode::ACCEPTED, &serde_json::json!({ "n": n })))
                }
            });
        let send = |key: &str| block(router.handle(enquiry_request(key)));
        assert_eq!(send("a").status(), 503);
        let first = send("a");
        let again = send("a");
        assert_eq!(
            (first.status(), again.status()),
            (StatusCode::ACCEPTED, StatusCode::ACCEPTED)
        );
        assert_eq!(first.body(), again.body());
        assert_eq!(runs.get(), 2);
        send("b");
        assert_eq!(runs.get(), 3);
        assert_eq!(send(&"k".repeat(101)).status(), 400);
    }

    /// A limiter whose binding is missing.
    struct Broken;

    impl RateLimit for Broken {
        fn allow<'a>(&'a self, _: &'a str, _: u32) -> LocalFuture<'a, Option<bool>> {
            Box::pin(async { None })
        }
    }

    #[test]
    fn a_missing_limiter_binding_is_503_and_forms_get_a_page() {
        let mut request = enquiry_request("a");
        request
            .headers_mut()
            .insert("accept", HeaderValue::from_static("text/html,*/*"));
        let response = block(router(ApiMode::Live).rate_limit(Broken).handle(request));
        assert_eq!(response.status(), 503);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert!(String::from_utf8_lossy(response.body()).contains("contact us"));
        let escaped = Problem::new(StatusCode::BAD_REQUEST, "<script>").into_page();
        assert!(!String::from_utf8_lossy(escaped.body()).contains("<script>"));
    }

    /// A published-file store that is down.
    struct Unreachable;

    impl PublishStore for Unreachable {
        fn get<'a>(&'a self, _: &'a str) -> LocalFuture<'a, Result<Option<Published>, SiteError>> {
            Box::pin(async { Err(SiteError::backend("bucket secret-name is gone")) })
        }
        fn put<'a>(&'a self, _: &'a str, _: Published) -> LocalFuture<'a, Result<(), SiteError>> {
            unreachable!("visitors only read")
        }
        fn delete<'a>(&'a self, _: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
            unreachable!("visitors only read")
        }
        fn list<'a>(&'a self, _: &'a str) -> LocalFuture<'a, Result<Vec<String>, SiteError>> {
            unreachable!("visitors only read")
        }
    }

    #[test]
    fn a_failing_published_store_is_503_and_hides_its_message() {
        let request = http::Request::get("/u/alice").body(Vec::new()).unwrap();
        let router = router(ApiMode::Live).serve("/u/", Unreachable);
        let response = block(router.handle(request));
        assert_eq!(response.status(), 503);
        assert!(!String::from_utf8_lossy(response.body()).contains("secret-name"));
    }

    #[test]
    fn off_answers_only_health() {
        let response = send(ApiMode::Off, "POST", "/api/v1/enquiry", SAME, 0);
        assert_eq!(response.status(), 503);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        let health = send(ApiMode::Off, "GET", HEALTH_PATH, &[], 0);
        let body: serde_json::Value = serde_json::from_slice(health.body()).unwrap();
        assert_eq!(body["mode"], "off");
        assert_eq!(body["routes"][0]["status"], "off");
    }

    #[test]
    fn unregistered_handler_is_reported() {
        let request = http::Request::get(HEALTH_PATH).body(Vec::new()).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let health = runtime.block_on(Router::new(&SITE, ApiMode::Preview).handle(request));
        let body: serde_json::Value = serde_json::from_slice(health.body()).unwrap();
        assert_eq!(body["routes"][0]["status"], "missing");
    }

    #[test]
    fn prefs_icon_and_api_mode_serde_round_trip() {
        let prefs = crate::prefs::Preferences {
            dyslexia: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        assert_eq!(
            serde_json::from_str::<crate::prefs::Preferences>(&json).unwrap(),
            prefs
        );
        assert_eq!(
            serde_json::from_str::<crate::prefs::Preferences>("{}").unwrap(),
            crate::prefs::Preferences::default()
        );
        let icon = crate::icons::Icon::Shield;
        let icon_json = serde_json::to_string(&icon).unwrap();
        assert_eq!(
            serde_json::from_str::<crate::icons::Icon>(&icon_json).unwrap(),
            icon
        );
        assert_eq!(serde_json::to_string(&ApiMode::Live).unwrap(), "\"live\"");
        assert_eq!(
            serde_json::from_str::<ApiMode>("\"preview\"").unwrap(),
            ApiMode::Preview
        );
        assert_eq!(serde_json::to_string(&ApiMode::Off).unwrap(), "\"off\"");
    }
}
