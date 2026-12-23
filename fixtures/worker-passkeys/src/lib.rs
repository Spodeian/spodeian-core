//! A Worker with only passkey sign-in, for the browser test in `e2e/`.
#![cfg(target_arch = "wasm32")]

use spodeian_site::SiteError;
use spodeian_site::manifest::{ApiRoute, Auth, Limit, Method, SiteManifest, Trust};
use spodeian_site::server::{
    D1Accounts, DELETE_ACCOUNT, END_SESSION, EXPORT, KvOutbox, LINK_FINISH, LINK_START, ME, Outbox,
    Passkeys, PreviewMailer, REGISTER_FINISH, REGISTER_START, Router, SESSIONS, SIGN_IN_FINISH,
    SIGN_IN_START, SIGN_OUT, Turnstile, mode, serve,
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

const fn signed_in(id: &'static str, method: Method, path: &'static str) -> ApiRoute {
    ApiRoute {
        id,
        method,
        path,
        why: &[Trust::Private],
        auth: Auth::Session,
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
        post(LINK_START, "/api/v1/email/start"),
        post(LINK_FINISH, "/api/v1/email/finish"),
        signed_in(ME, Method::Get, "/api/v1/me"),
        signed_in(SESSIONS, Method::Get, "/api/v1/me/sessions"),
        signed_in(SIGN_OUT, Method::Post, "/api/v1/me/sign-out"),
        signed_in(END_SESSION, Method::Post, "/api/v1/me/sessions/end"),
        signed_in(EXPORT, Method::Get, "/api/v1/me/export"),
        signed_in(DELETE_ACCOUNT, Method::Post, "/api/v1/me/delete"),
    ],
    ..SiteManifest::DEFAULTS
};

/// Passes the token `ok`, so the test needs no network.
struct TestTurnstile;

impl Turnstile for TestTurnstile {
    async fn verify(&self, token: &str, _ip: Option<&str>) -> Result<bool, SiteError> {
        Ok(token == "ok")
    }
}

#[event(fetch, respond_with_errors)]
async fn fetch(request: HttpRequest, env: Env, _ctx: Context) -> worker::Result<HttpResponse> {
    // The browser needs a page on this origin to run the ceremonies from.
    if request.uri().path() == "/" {
        return Ok(
            worker::Response::from_html("<!doctype html><title>Passkeys</title>")?.try_into()?,
        );
    }
    // This fixture is never deployed, so the test may read the mail it "sent".
    if request.uri().path() == "/last-mail" {
        let mails = KvOutbox(env.kv("OUTBOX")?)
            .list()
            .await
            .map_err(|why| worker::Error::RustError(why.to_string()))?;
        let text = mails.first().map_or("", |mail| mail.text.as_str());
        return Ok(worker::Response::ok(text)?.try_into()?);
    }
    let origin = env.var("ORIGIN")?.to_string();
    let accounts = D1Accounts(env.d1("DB")?);
    let passkeys = Passkeys::new(&origin, "Passkeys", accounts, Some(TestTurnstile))
        .map_err(|why| worker::Error::RustError(why.to_string()))?
        .email_links(
            "hello@passkeys.test",
            "/sign-in",
            PreviewMailer(KvOutbox(env.kv("OUTBOX")?)),
        );
    let router = passkeys.mount(Router::new(&SITE, mode(&env)));
    serve(&router, request).await
}
