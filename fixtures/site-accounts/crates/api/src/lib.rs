//! The Worker: passkey and emailed-link accounts. Local only, so Turnstile accepts "ok".
#![cfg(target_arch = "wasm32")]

use shared::SITE;
use std::rc::Rc;

use spodeian_site::SiteError;
use spodeian_site::server::{
    D1Accounts, D1Moderation, D1Profiles, KvOutbox, Limits, Moderation, Outbox, Passkeys,
    PreviewMailer, Profiles, R2Published, Router, Turnstile, Uploads, mode, serve,
};
use worker::{Context, Env, HttpRequest, HttpResponse, event};

/// Passes the token `ok`, so the test needs no network.
struct TestTurnstile;

impl Turnstile for TestTurnstile {
    async fn verify(&self, token: &str, _ip: Option<&str>) -> Result<bool, SiteError> {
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
            .map_err(|why| worker::Error::RustError(why.to_string()))?;
        let text = mails.first().map_or("", |mail| mail.text.as_str());
        return worker::Response::ok(text)?.try_into();
    }
    let origin = env.var("ORIGIN")?.to_string();
    let files = Rc::new(R2Published(env.bucket("PUBLISHED")?));
    let profiles = Profiles::new(
        D1Profiles(env.d1("DB")?),
        files.clone(),
        &origin,
        "Club",
        include_str!("../profile.html"),
    );
    let passkeys = Passkeys::new(
        &origin,
        "Club",
        D1Accounts(env.d1("DB")?),
        Some(TestTurnstile),
    )
    .map_err(|why| worker::Error::RustError(why.to_string()))?
    .email_links(
        "hello@club.test",
        "/sign-in",
        PreviewMailer(KvOutbox(env.kv("OUTBOX")?)),
    );
    // The test Worker has no Cloudflare Access in front; a real site checks its Access JWT.
    let router = Router::new(&SITE, mode(&env))
        .admin(|request| request.headers().contains_key("x-test-staff"))
        .serve("/u/", files.clone())
        .serve("/data/", files.clone())
        .serve("/uploads/", files.clone());
    let (router, profiles) = profiles.mount(router);
    let (router, moderation) =
        Moderation::new(D1Moderation(env.d1("DB")?), profiles.clone()).mount(router);
    let (router, uploads) = Uploads::new(files, Limits::DEFAULT).mount(router);
    let router = passkeys
        .holds(profiles)
        .holds(moderation)
        .holds(uploads)
        .mount(router);
    serve(&router, request).await
}
