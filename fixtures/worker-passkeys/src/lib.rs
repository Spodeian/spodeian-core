//! A Worker with only passkey sign-in, for the browser test in `e2e/`.
#![cfg(target_arch = "wasm32")]

use spodeian_site::manifest::{ApiRoute, Auth, Limit, Method, SiteManifest, Trust};
use spodeian_site::server::{
    D1Accounts, Passkeys, REGISTER_FINISH, REGISTER_START, Router, SIGN_IN_FINISH, SIGN_IN_START,
    mode, serve,
};
use worker::{Context, Env, HttpRequest, HttpResponse, event};

const fn post(id: &'static str, path: &'static str) -> ApiRoute {
    ApiRoute {
        id,
        method: Method::Post,
        path,
        why: &[Trust::Authority],
        auth: Auth::Public,
        effects: &[],
        limit: Limit::per_minute(60),
    }
}

static SITE: SiteManifest = SiteManifest {
    id: "passkeys",
    api: &[
        post(REGISTER_START, "/api/v1/passkey/register/start"),
        post(REGISTER_FINISH, "/api/v1/passkey/register/finish"),
        post(SIGN_IN_START, "/api/v1/passkey/sign-in/start"),
        post(SIGN_IN_FINISH, "/api/v1/passkey/sign-in/finish"),
    ],
    ..SiteManifest::DEFAULTS
};

#[event(fetch, respond_with_errors)]
async fn fetch(request: HttpRequest, env: Env, _ctx: Context) -> worker::Result<HttpResponse> {
    // The browser needs a page on this origin to run the ceremonies from.
    if request.uri().path() == "/" {
        return Ok(
            worker::Response::from_html("<!doctype html><title>Passkeys</title>")?.try_into()?,
        );
    }
    let origin = env.var("ORIGIN")?.to_string();
    let passkeys = Passkeys::new(&origin, "Passkeys", D1Accounts(env.d1("DB")?))
        .map_err(worker::Error::RustError)?;
    let router = passkeys.mount(Router::new(&SITE, mode(&env)));
    serve(&router, request).await
}
