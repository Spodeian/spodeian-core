//! One typed API client for every client: the route comes from the manifest, the request and
//! response types from the project's `shared` crate, so a changed route changes every caller.
//!
//! **Stability: Experimental**
//!
//! **Contexts: browser | native**

// shortcut: only the browser calls these until the native client (P11f) does too.
#![cfg_attr(not(all(feature = "web", target_arch = "wasm32")), allow(dead_code))]

use std::marker::PhantomData;

use serde::{Serialize, de::DeserializeOwned};

use crate::manifest::{ApiRoute, Method};

/// A route and the types that cross it. Declare these in `shared`, next to the route:
/// `pub const PLACES: Endpoint<(), Places> = Endpoint::new(&API[0]);`
///
/// **Stability: Experimental** · **Contexts: const | browser | native**
pub struct Endpoint<Req, Res> {
    /// The manifest entry; its path and method are what get called.
    pub route: &'static ApiRoute,
    types: PhantomData<fn(&Req) -> Res>,
}

impl<Req, Res> Endpoint<Req, Res> {
    /// The endpoint for `route`.
    #[must_use]
    pub const fn new(route: &'static ApiRoute) -> Self {
        Self {
            route,
            types: PhantomData,
        }
    }
}

/// Why a call did not give an answer.
///
/// **Stability: Experimental** · **Contexts: browser | native**
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// The site has no API here (mode `off`, or not configured); show a "not available" notice.
    Unavailable,
    /// The server refused, with a message that is safe to show.
    Problem {
        /// HTTP status.
        status: u16,
        /// What the server said.
        detail: String,
    },
    /// The request never got an answer.
    Network(String),
    /// The answer was not what the endpoint promises.
    Decode(String),
}

/// A request ready to send.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Prepared {
    pub method: &'static str,
    pub path: &'static str,
    /// JSON, absent for `()` and for `GET`.
    pub body: Option<String>,
    /// Makes a retry of a state-changing call act once (§15.6).
    pub idempotency_key: Option<String>,
}

pub(crate) fn prepare<Req: Serialize, Res>(
    endpoint: &Endpoint<Req, Res>,
    body: &Req,
    key: String,
) -> Result<Prepared, ApiError> {
    let route = endpoint.route;
    let get = route.method == Method::Get;
    let json = serde_json::to_string(body).map_err(|e| ApiError::Decode(e.to_string()))?;
    Ok(Prepared {
        method: match route.method {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
        },
        path: route.path,
        body: (!get && json != "null").then_some(json),
        idempotency_key: (!get).then_some(key),
    })
}

/// An answer, from its status and body.
pub(crate) fn parse<Res: DeserializeOwned>(status: u16, body: &str) -> Result<Res, ApiError> {
    if (200..300).contains(&status) {
        // `()` answers with an empty body.
        let body = if body.trim().is_empty() { "null" } else { body };
        return serde_json::from_str(body).map_err(|e| ApiError::Decode(e.to_string()));
    }
    if status == 503 {
        return Err(ApiError::Unavailable);
    }
    let detail = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v["detail"].as_str().map(str::to_string))
        .unwrap_or_default();
    Err(ApiError::Problem { status, detail })
}

/// Calls the site's own Worker.
///
/// **Stability: Experimental** · **Contexts: browser | native**
#[derive(Debug, Clone, Default)]
pub struct ApiClient {
    /// Where the Worker is; empty for the page's own origin.
    base: String,
}

impl ApiClient {
    /// A client for the Worker at `base`, such as `"https://example.com"`.
    #[must_use]
    pub fn at(base: impl Into<String>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_string(),
        }
    }

    /// A client for the page's own origin, with its cookies.
    #[must_use]
    pub fn same_origin() -> Self {
        Self::default()
    }
}

#[cfg(all(feature = "web", target_arch = "wasm32"))]
impl ApiClient {
    /// Calls `endpoint` with `body` (`&()` for none).
    ///
    /// # Errors
    /// [`ApiError`] when the server refuses, is unavailable, or can't be reached.
    pub async fn call<Req: Serialize, Res: DeserializeOwned>(
        &self,
        endpoint: &Endpoint<Req, Res>,
        body: &Req,
    ) -> Result<Res, ApiError> {
        use wasm_bindgen::{JsCast as _, JsValue};
        use wasm_bindgen_futures::JsFuture;

        let network = |e: JsValue| ApiError::Network(format!("{e:?}"));
        let window = web_sys::window().ok_or_else(|| ApiError::Network("no window".to_string()))?;
        let key = window.crypto().map_err(network)?.random_uuid();
        let request = prepare(endpoint, body, key)?;

        let init = web_sys::RequestInit::new();
        init.set_method(request.method);
        let headers = web_sys::Headers::new().map_err(network)?;
        if let Some(json) = &request.body {
            headers
                .set("content-type", "application/json")
                .map_err(network)?;
            init.set_body(&JsValue::from_str(json));
        }
        if let Some(key) = &request.idempotency_key {
            headers.set("idempotency-key", key).map_err(network)?;
        }
        init.set_headers(&headers);
        let url = format!("{}{}", self.base, request.path);
        let response = JsFuture::from(window.fetch_with_str_and_init(&url, &init))
            .await
            .map_err(network)?
            .dyn_into::<web_sys::Response>()
            .map_err(network)?;
        let text = JsFuture::from(response.text().map_err(network)?)
            .await
            .map_err(network)?
            .as_string()
            .unwrap_or_default();
        parse(response.status(), &text)
    }
}

#[cfg(all(feature = "native", not(target_arch = "wasm32")))]
impl ApiClient {
    /// Calls `endpoint` with `body` (`&()` for none).
    ///
    /// # Errors
    /// [`ApiError`] when the server refuses, is unavailable, or can't be reached.
    // shortcut: no session yet; add the bearer token with native sign-in (§15.8).
    pub async fn call<Req: Serialize, Res: DeserializeOwned>(
        &self,
        endpoint: &Endpoint<Req, Res>,
        body: &Req,
    ) -> Result<Res, ApiError> {
        let network = |e: reqwest::Error| ApiError::Network(e.to_string());
        let request = prepare(endpoint, body, uuid::Uuid::new_v4().to_string())?;
        let method = reqwest::Method::from_bytes(request.method.as_bytes())
            .map_err(|e| ApiError::Network(e.to_string()))?;
        let mut call =
            reqwest::Client::new().request(method, format!("{}{}", self.base, request.path));
        if let Some(json) = request.body {
            call = call.header("content-type", "application/json").body(json);
        }
        if let Some(key) = request.idempotency_key {
            call = call.header("idempotency-key", key);
        }
        // Same-origin checks look for an `Origin` header the way a browser sends it.
        call = call.header("origin", &self.base);
        let response = call.send().await.map_err(network)?;
        let status = response.status().as_u16();
        parse(status, &response.text().await.map_err(network)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Auth, Limit, Trust};

    const ROUTE: ApiRoute = ApiRoute {
        id: "book",
        method: Method::Post,
        path: "/api/v1/book",
        why: &[Trust::Authority],
        auth: Auth::Public,
        effects: &[],
        limit: Limit::per_minute(10),
    };
    const LOOKUP: ApiRoute = ApiRoute {
        method: Method::Get,
        path: "/api/v1/places",
        ..ROUTE
    };

    #[derive(Serialize)]
    struct Booking {
        seats: u8,
    }

    #[test]
    fn a_post_carries_its_body_and_a_key_but_a_get_neither() {
        let post = Endpoint::<Booking, ()>::new(&ROUTE);
        let sent = prepare(&post, &Booking { seats: 2 }, "k".into()).unwrap();
        assert_eq!(sent.method, "POST");
        assert_eq!(sent.path, "/api/v1/book");
        assert_eq!(sent.body.as_deref(), Some(r#"{"seats":2}"#));
        assert_eq!(sent.idempotency_key.as_deref(), Some("k"));

        let get = Endpoint::<(), ()>::new(&LOOKUP);
        let sent = prepare(&get, &(), "k".into()).unwrap();
        assert_eq!(
            (sent.method, sent.body, sent.idempotency_key),
            ("GET", None, None)
        );
        // A post with nothing to say sends no body, but still a key.
        let none = prepare(&Endpoint::<(), ()>::new(&ROUTE), &(), "k".into()).unwrap();
        assert_eq!(
            (none.body, none.idempotency_key.as_deref()),
            (None, Some("k"))
        );
    }

    /// Answers one request on a local port with `status` and `body`; hands back what it read.
    #[cfg(all(feature = "native", not(target_arch = "wasm32")))]
    async fn serve_once(
        status: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0; 4096];
            let n = socket.read(&mut buffer).await.unwrap();
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&buffer[..n]).to_lowercase()
        });
        (base, seen)
    }

    #[cfg(all(feature = "native", not(target_arch = "wasm32")))]
    #[tokio::test]
    async fn the_native_client_sends_what_the_browser_does() {
        let (base, seen) = serve_once("200 OK", r#"{"left":4}"#).await;
        let places = Endpoint::<Booking, serde_json::Value>::new(&ROUTE);
        let answer = ApiClient::at(format!("{base}/"))
            .call(&places, &Booking { seats: 2 })
            .await
            .unwrap();
        assert_eq!(answer["left"], 4);
        let request = seen.await.unwrap();
        assert!(
            request.starts_with("post /api/v1/book http/1.1"),
            "{request}"
        );
        for header in [
            "content-type: application/json",
            "idempotency-key: ",
            "origin: http://127.0.0.1",
        ] {
            assert!(request.contains(header), "{header} in {request}");
        }
        assert!(request.ends_with(r#"{"seats":2}"#), "{request}");

        let (base, _seen) = serve_once("503 Service Unavailable", "{}").await;
        let refused = ApiClient::at(base)
            .call(&places, &Booking { seats: 1 })
            .await;
        assert_eq!(refused.unwrap_err(), ApiError::Unavailable);
        // Nobody listening.
        let nobody = ApiClient::at("http://127.0.0.1:1")
            .call(&places, &Booking { seats: 1 })
            .await;
        assert!(matches!(nobody, Err(ApiError::Network(_))));
    }

    #[test]
    fn answers_become_values_or_errors() {
        assert_eq!(parse::<u8>(200, "4"), Ok(4));
        assert_eq!(parse::<()>(204, ""), Ok(()));
        assert!(matches!(parse::<u8>(200, "x"), Err(ApiError::Decode(_))));
        assert_eq!(parse::<u8>(503, "{}"), Err(ApiError::Unavailable));
        assert_eq!(
            parse::<u8>(409, r#"{"detail":"Taken."}"#),
            Err(ApiError::Problem {
                status: 409,
                detail: "Taken.".into()
            })
        );
        // Not problem+json, such as a proxy's page: still an error, with no detail to show.
        assert_eq!(
            parse::<u8>(502, "<html>"),
            Err(ApiError::Problem {
                status: 502,
                detail: String::new()
            })
        );
    }
}
