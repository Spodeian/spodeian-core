//! The Worker: the one trusted route in `SITE.api`.
#![cfg(target_arch = "wasm32")]

use shared::SITE;
use spodeian_site::server::{CloudflareRateLimit, Router, json, mode, serve};
use worker::{Context, Env, HttpRequest, HttpResponse, event};

#[event(fetch, respond_with_errors)]
async fn fetch(request: HttpRequest, env: Env, _ctx: Context) -> worker::Result<HttpResponse> {
    let router = Router::new(&SITE, mode(&env))
        .rate_limit(CloudflareRateLimit(env))
        .on("places", |_| async {
            let places = serde_json::json!({ "left": 4 });
            Ok(json(Default::default(), &places))
        });
    serve(&router, request).await
}
