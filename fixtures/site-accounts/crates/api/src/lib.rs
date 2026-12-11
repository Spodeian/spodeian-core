//! The Worker: passkey and emailed-link accounts. Local only, so Turnstile accepts "ok".
#![cfg(target_arch = "wasm32")]

use shared::SITE;
use spodeian_site::server::{
    D1Accounts, KvOutbox, Outbox, Passkeys, PreviewMailer, Router, Turnstile, mode, serve,
};
use worker::{Context, Env, HttpRequest, HttpResponse, event};

/// Passes the token `ok`, so the test needs no network.
struct TestTurnstile;

impl Turnstile for TestTurnstile {
    async fn verify(&self, token: &str, _ip: Option<&str>) -> Result<bool, String> {
        Ok(token == "ok")
    }
}

#[event(fetch, respond_with_errors)]
async fn fetch(request: HttpRequest, env: Env, _ctx: Context) -> worker::Result<HttpResponse> {
    // The test may read the mail the Worker "sent".
    if request.uri().path() == "/last-mail" {
        let mails = KvOutbox(env.kv("OUTBOX")?)
            .list()
            .await
            .map_err(worker::Error::RustError)?;
        let text = mails.first().map_or("", |mail| mail.text.as_str());
        return worker::Response::ok(text)?.try_into();
    }
    let origin = env.var("ORIGIN")?.to_string();
    let passkeys = Passkeys::new(
        &origin,
        "Club",
        D1Accounts(env.d1("DB")?),
        Some(TestTurnstile),
    )
    .map_err(worker::Error::RustError)?
    .email_links(
        "hello@club.test",
        "/sign-in",
        PreviewMailer(KvOutbox(env.kv("OUTBOX")?)),
    );
    let router = passkeys.mount(Router::new(&SITE, mode(&env)));
    serve(&router, request).await
}
