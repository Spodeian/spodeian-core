//! The built-in enquiry route and the mail effect behind it (plan §15.3, §15.5).
//!
//! **Stability: Experimental**
//!
//! **Contexts: build | worker | native**

use crate::SiteError;
use std::{cell::RefCell, collections::BTreeMap};

use http::{StatusCode, header};
use serde::{Deserialize, Serialize};

use super::{ApiMode, Problem, Request, Response, Turnstile, client_ip, escape, html, json};
use crate::manifest::{ApiRoute, Auth, Effect, Limit, Method, Trust};

/// One outgoing message.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Email {
    /// Sender address, on a domain the project controls.
    pub from: String,
    /// Recipient.
    pub to: String,
    /// Where a reply goes.
    pub reply_to: Option<String>,
    /// Subject line.
    pub subject: String,
    /// Plain-text body.
    pub text: String,
}

/// Sends email.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[expect(async_fn_in_trait, reason = "no `Send` bound by design (§10.4 rule 2)")]
pub trait Mailer {
    /// Delivers one message. The error is for the log, never for the caller of the API.
    async fn send(&self, email: &Email) -> Result<(), SiteError>;
}

/// Where preview mail is kept for the owner to read, instead of being sent.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[expect(async_fn_in_trait, reason = "no `Send` bound by design (§10.4 rule 2)")]
pub trait Outbox {
    /// Records one message.
    async fn push(&self, email: &Email) -> Result<(), SiteError>;
    /// The recorded messages, newest first.
    async fn list(&self) -> Result<Vec<Email>, SiteError>;
}

/// An [`Outbox`] in memory, for tests and native tools.
///
/// **Stability: Experimental** · **Contexts: build | native**
#[derive(Debug, Default)]
pub struct MemoryOutbox(RefCell<Vec<Email>>);

impl Outbox for MemoryOutbox {
    async fn push(&self, email: &Email) -> Result<(), SiteError> {
        self.0.borrow_mut().push(email.clone());
        Ok(())
    }

    async fn list(&self) -> Result<Vec<Email>, SiteError> {
        Ok(self.0.borrow().iter().rev().cloned().collect())
    }
}

/// The preview [`Mailer`]: records, never sends.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Default)]
pub struct PreviewMailer<O>(pub O);

impl<O: Outbox> Mailer for PreviewMailer<O> {
    async fn send(&self, email: &Email) -> Result<(), SiteError> {
        self.0.push(email).await
    }
}

/// The live or the preview implementation of an effect, chosen once from [`ApiMode`].
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug)]
pub enum ByMode<L, P> {
    /// Real effects.
    Live(L),
    /// Recording fakes.
    Preview(P),
}

impl<L, P> ByMode<L, P> {
    /// Builds only the side `mode` calls for: `live` is never run outside [`ApiMode::Live`].
    /// `None` (off, or the binding is missing) means the route refuses requests; a missing
    /// live binding never falls back to preview (§15.3).
    pub fn pick(
        mode: ApiMode,
        live: impl FnOnce() -> Option<L>,
        preview: impl FnOnce() -> Option<P>,
    ) -> Option<Self> {
        match mode {
            ApiMode::Live => live().map(Self::Live),
            ApiMode::Preview => preview().map(Self::Preview),
            ApiMode::Off => None,
        }
    }
}

impl<L: Turnstile, P: Turnstile> Turnstile for ByMode<L, P> {
    async fn verify(&self, token: &str, ip: Option<&str>) -> Result<bool, SiteError> {
        match self {
            Self::Live(live) => live.verify(token, ip).await,
            Self::Preview(preview) => preview.verify(token, ip).await,
        }
    }
}

impl<L: Mailer, P: Mailer> Mailer for ByMode<L, P> {
    async fn send(&self, email: &Email) -> Result<(), SiteError> {
        match self {
            Self::Live(live) => live.send(email).await,
            Self::Preview(preview) => preview.send(email).await,
        }
    }
}

/// What a visitor sends. Fields beyond these are included in the mail as written.
///
/// **Stability: Experimental** · **Contexts: build | browser | worker | native**
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enquiry {
    /// Who is asking.
    #[serde(default)]
    pub name: String,
    /// Reply address; this or `phone` is required.
    #[serde(default)]
    pub email: String,
    /// Reply number.
    #[serde(default)]
    pub phone: String,
    /// What they want.
    #[serde(default)]
    pub message: String,
    /// The site's own fields, such as a topic.
    #[serde(flatten)]
    pub extra: BTreeMap<String, String>,
}

/// A field the page hides from people. Anything in it means a bot filled the form.
const HONEYPOT: &str = "website";
/// The field the Turnstile widget adds to a form.
const TOKEN: &str = "cf-turnstile-response";

/// Longest value of one of the site's own fields.
const EXTRA_MAX: usize = 200;

impl Enquiry {
    /// Trims every field and checks it.
    ///
    /// # Errors
    /// A sentence the visitor can act on.
    pub fn validate(mut self) -> Result<Self, &'static str> {
        for field in [
            &mut self.name,
            &mut self.email,
            &mut self.phone,
            &mut self.message,
        ]
        .into_iter()
        .chain(self.extra.values_mut())
        {
            *field = field.trim().to_string();
        }
        let chars = |s: &str| s.chars().count();

        // Line breaks in header or labelled fields could forge lines of the mail.
        let single_line = [&self.name, &self.email, &self.phone]
            .into_iter()
            .chain(self.extra.keys())
            .chain(self.extra.values());
        if single_line
            .into_iter()
            .any(|s| s.contains(char::is_control))
        {
            return Err("Please remove line breaks from the short fields.");
        }
        if !(2..=120).contains(&chars(&self.name)) {
            return Err("Please give your name (2 to 120 characters).");
        }
        if self.email.is_empty() && self.phone.is_empty() {
            return Err("Please give an email address or phone number so we can reply.");
        }
        if !self.email.is_empty() && !plausible_email(&self.email) {
            return Err("Please give a valid email address.");
        }
        if !self.phone.is_empty() {
            let digits = self.phone.chars().filter(char::is_ascii_digit).count();
            let allowed = |c: char| c.is_ascii_digit() || " +-()".contains(c);
            if !(8..=15).contains(&digits) || !self.phone.chars().all(allowed) {
                return Err("Please give a valid phone number.");
            }
        }
        if !(1..=1500).contains(&chars(&self.message)) {
            return Err("Please write a message of up to 1500 characters.");
        }
        if self.extra.len() > 10
            || self
                .extra
                .iter()
                .any(|(k, v)| chars(k) > 40 || chars(v) > EXTRA_MAX)
        {
            return Err("One of the fields is too long.");
        }
        Ok(self)
    }

    fn to_email(&self, config: &EnquiryConfig) -> Email {
        let mut text = format!(
            "Name: {}\nEmail: {}\nPhone: {}\n",
            self.name, self.email, self.phone
        );
        for (key, value) in &self.extra {
            text.push_str(&format!("{key}: {value}\n"));
        }
        text.push_str(&format!("\n{}\n", self.message));
        Email {
            from: config.from.clone(),
            to: config.to.clone(),
            reply_to: (!self.email.is_empty()).then(|| self.email.clone()),
            subject: format!("{} enquiry from {}", config.brand, self.name),
            text,
        }
    }
}

pub(super) fn plausible_email(address: &str) -> bool {
    address.len() <= 254
        && !address.contains(char::is_whitespace)
        && !address.contains([',', ';', '<', '>'])
        && address.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        })
}

/// Where enquiries go.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone)]
pub struct EnquiryConfig {
    /// Brand name, for the subject and the reply page.
    pub brand: String,
    /// Sender address.
    pub from: String,
    /// The owner's inbox, also offered to the visitor when mail fails.
    pub to: String,
}

/// `POST /api/v1/enquiry`: JSON from scripts, or a plain HTML form (which gets a page back).
///
/// A filled `website` honeypot is answered like a success and dropped. The Turnstile token
/// is read from `cf-turnstile-response`.
///
/// # Errors
/// 415, 400 or 422 for a bad request, 403 for a failed spam check; 503 when mail or the
/// check is not configured or fails.
pub async fn enquiry(
    request: Request,
    config: &EnquiryConfig,
    mailer: Option<&impl Mailer>,
    turnstile: Option<&impl Turnstile>,
) -> Result<Response, Problem> {
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let (mut fields, form): (Enquiry, bool) = match content_type.as_str() {
        "application/json" => (
            serde_json::from_slice(request.body()).map_err(|_| {
                Problem::new(StatusCode::BAD_REQUEST, "The request is not valid JSON.")
            })?,
            false,
        ),
        "application/x-www-form-urlencoded" => {
            let map: serde_json::Map<_, _> = form_urlencoded::parse(request.body())
                .map(|(k, v)| (k.into_owned(), v.into_owned().into()))
                .collect();
            let fields = serde_json::from_value(map.into())
                .map_err(|_| Problem::new(StatusCode::BAD_REQUEST, "The form is not valid."))?;
            (fields, true)
        }
        _ => {
            return Err(Problem::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Send JSON or a form.",
            ));
        }
    };
    let accepted = || {
        if form {
            thanks_page(&config.brand)
        } else {
            json(
                StatusCode::ACCEPTED,
                &serde_json::json!({ "status": "accepted" }),
            )
        }
    };
    if fields.extra.remove(HONEYPOT).is_some_and(|v| !v.is_empty()) {
        return Ok(accepted());
    }
    let token = fields.extra.remove(TOKEN).unwrap_or_default();
    // Checked before the token, which is single-use, so a typo can be corrected.
    let enquiry = fields
        .validate()
        .map_err(|why| Problem::new(StatusCode::UNPROCESSABLE_ENTITY, why))?;

    let unavailable = || {
        Problem::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "We could not send that. Please email {} instead.",
                config.to
            ),
        )
    };
    let passed = turnstile
        .ok_or_else(unavailable)?
        .verify(&token, client_ip(&request))
        .await
        .map_err(|why| {
            log_error(&why);
            unavailable()
        })?;
    if !passed {
        return Err(Problem::new(
            StatusCode::FORBIDDEN,
            format!(
                "The spam check did not pass. Please try again, or email {}.",
                config.to
            ),
        ));
    }
    mailer
        .ok_or_else(unavailable)?
        .send(&enquiry.to_email(config))
        .await
        .map_err(|why| {
            log_error(&why);
            unavailable()
        })?;
    Ok(accepted())
}

fn log_error(why: &SiteError) {
    // Never the message itself: it holds personal details.
    #[cfg(target_arch = "wasm32")]
    worker::console_error!("enquiry mail failed: {why}");
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("enquiry mail failed: {why}");
}

fn thanks_page(brand: &str) -> Response {
    let brand = escape(brand);
    html(
        "Message sent",
        &format!(
            "<p>Thank you. {brand} has your message.</p><p><a href=\"/\">Back to the site</a></p>"
        ),
    )
}

/// The route of [`outbox`], for `SITE.api`. It is [`Auth::Admin`], so register a check with
/// [`Router::admin`](super::Router::admin).
pub const OUTBOX_ROUTE: ApiRoute = ApiRoute {
    id: "outbox",
    method: Method::Get,
    path: "/api/v1/_outbox",
    why: &[Trust::Private],
    auth: Auth::Admin,
    effects: &[] as &[Effect],
    limit: Limit::per_minute(10),
};

/// `GET /api/v1/_outbox`: the recorded preview mail. `None` outside preview answers 404.
///
/// # Errors
/// 404 when there is no outbox, 503 when it cannot be read.
pub async fn outbox(outbox: Option<&impl Outbox>) -> Result<Response, Problem> {
    let mail = outbox
        .ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "No such route."))?
        .list()
        .await
        .map_err(|_| {
            Problem::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "The outbox is unavailable.",
            )
        })?;
    Ok(json(StatusCode::OK, &serde_json::json!(mail)))
}

#[cfg(target_arch = "wasm32")]
mod cloudflare {
    use worker::{SendEmail, SendEmailBuilder, kv::KvStore};

    use super::{Email, Mailer, Outbox};
    use crate::SiteError;

    /// The live [`Mailer`]: Cloudflare's `send_email` binding.
    ///
    /// **Stability: Experimental** · **Contexts: worker**
    pub struct CloudflareMailer(pub SendEmail);

    impl Mailer for CloudflareMailer {
        async fn send(&self, email: &Email) -> Result<(), SiteError> {
            let mut builder =
                SendEmailBuilder::builder(&email.from, &email.to, &email.subject).text(&email.text);
            if let Some(reply_to) = &email.reply_to {
                builder = builder.reply_to(reply_to);
            }
            self.0
                .send_with_builder(&builder.build())
                .await
                .map(|_| ())
                .map_err(|err| SiteError::backend(format!("{err:?}")))
        }
    }

    /// Preview mail in KV, one key per message, dropped after a week.
    ///
    /// **Stability: Experimental** · **Contexts: worker**
    pub struct KvOutbox(pub KvStore);

    const PREFIX: &str = "outbox:";
    const KEEP_SECONDS: u64 = 7 * 24 * 60 * 60;

    impl Outbox for KvOutbox {
        async fn push(&self, email: &Email) -> Result<(), SiteError> {
            let body = serde_json::to_string(email).map_err(SiteError::backend)?;
            // Not logged: even preview mail can hold a real visitor's details.
            worker::console_log!("preview mail recorded in the outbox, not sent");
            // KV lists keys in order, so counting down puts the newest first; the random part
            // avoids collisions.
            let key = format!(
                "{PREFIX}{:020}-{:08}",
                u64::MAX - js_sys::Date::now() as u64,
                (js_sys::Math::random() * 1e8) as u64
            );
            self.0
                .put(&key, body)
                .map_err(SiteError::backend)?
                .expiration_ttl(KEEP_SECONDS)
                .execute()
                .await
                .map_err(SiteError::backend)
        }

        async fn list(&self) -> Result<Vec<Email>, SiteError> {
            // shortcut: newest 100 messages, one read each; page when a preview needs more.
            let keys = self
                .0
                .list()
                .prefix(PREFIX.into())
                .limit(100)
                .execute()
                .await
                .map_err(SiteError::backend)?
                .keys;
            let mut mail = Vec::new();
            for key in keys {
                if let Some(email) = self
                    .0
                    .get(&key.name)
                    .json()
                    .await
                    .map_err(SiteError::backend)?
                {
                    mail.push(email);
                }
            }
            Ok(mail)
        }
    }
}
#[cfg(target_arch = "wasm32")]
pub use cloudflare::{CloudflareMailer, KvOutbox};

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// A live mailer that must not be reached.
    struct Tripwire<'a>(&'a Cell<u32>);

    impl Mailer for Tripwire<'_> {
        async fn send(&self, _: &Email) -> Result<(), SiteError> {
            self.0.set(self.0.get() + 1);
            Ok(())
        }
    }

    /// Passes the token "ok".
    struct Token;

    impl Turnstile for Token {
        async fn verify(&self, token: &str, _: Option<&str>) -> Result<bool, SiteError> {
            Ok(token == "ok")
        }
    }

    fn block<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn config() -> EnquiryConfig {
        EnquiryConfig {
            brand: "A & B".into(),
            from: "site@example.test".into(),
            to: "owner@example.test".into(),
        }
    }

    fn post(content_type: &str, body: &str) -> Request {
        http::Request::post("https://example.test/api/v1/enquiry")
            .header("content-type", content_type)
            .body(body.as_bytes().to_vec())
            .unwrap()
    }

    const GOOD: &str = r#"{"name":"Sam","email":"sam@example.test","message":"Hello","topic":"Workshop","cf-turnstile-response":"ok"}"#;

    #[test]
    fn preview_never_reaches_a_live_effect() {
        for mode in [ApiMode::Preview, ApiMode::Off] {
            let sent = Cell::new(0);
            let built = Cell::new(false);
            let mailer = ByMode::pick(
                mode,
                || {
                    built.set(true);
                    Some(Tripwire(&sent))
                },
                || Some(PreviewMailer(MemoryOutbox::default())),
            );
            let result = block(enquiry(
                post("application/json", GOOD),
                &config(),
                mailer.as_ref(),
                Some(&Token),
            ));
            assert!(!built.get() && sent.get() == 0, "{mode:?} touched live");
            match mailer {
                Some(ByMode::Preview(PreviewMailer(outbox))) => {
                    assert_eq!(result.unwrap().status(), 202);
                    assert_eq!(block(outbox.list()).unwrap().len(), 1);
                }
                _ => assert_eq!(result.unwrap_err().status, 503),
            }
        }
    }

    #[test]
    fn live_without_a_binding_refuses_instead_of_previewing() {
        let mailer: Option<ByMode<Tripwire<'_>, PreviewMailer<MemoryOutbox>>> = ByMode::pick(
            ApiMode::Live,
            || None,
            || Some(PreviewMailer(MemoryOutbox::default())),
        );
        assert!(mailer.is_none());
    }

    #[test]
    fn a_plain_form_gets_a_page_and_the_mail_holds_the_extra_fields() {
        let mailer = PreviewMailer(MemoryOutbox::default());
        let request = post(
            "application/x-www-form-urlencoded; charset=UTF-8",
            "name=Sam+Lee&phone=0400+000+000&message=Hi%0Athere&topic=Workshop&website=&cf-turnstile-response=ok",
        );
        let response = block(enquiry(request, &config(), Some(&mailer), Some(&Token))).unwrap();
        assert_eq!(response.status(), 200);
        assert!(String::from_utf8_lossy(response.body()).contains("A &amp; B"));
        let mail = block(mailer.0.list()).unwrap();
        assert_eq!(mail[0].reply_to, None);
        assert!(mail[0].text.contains("topic: Workshop"));
        assert!(mail[0].text.ends_with("Hi\nthere\n"));
    }

    #[test]
    fn spam_checks() {
        let mailer = PreviewMailer(MemoryOutbox::default());
        let send = |body: &str, turnstile: Option<&Token>| {
            block(enquiry(
                post("application/json", body),
                &config(),
                Some(&mailer),
                turnstile,
            ))
        };
        let wrong = GOOD.replace(r#"response":"ok"#, r#"response":"no"#);
        assert_eq!(send(&wrong, Some(&Token)).unwrap_err().status, 403);
        assert_eq!(send(GOOD, None).unwrap_err().status, 503);
        let bot = GOOD.replace(r#""name""#, r#""website":"spam","name""#);
        assert_eq!(send(&bot, Some(&Token)).unwrap().status(), 202);
        assert!(block(mailer.0.list()).unwrap().is_empty());
    }

    #[test]
    fn bad_enquiries_are_refused() {
        let status = |content_type: &str, body: &str| {
            let mailer = PreviewMailer(MemoryOutbox::default());
            block(enquiry(
                post(content_type, body),
                &config(),
                Some(&mailer),
                Some(&Token),
            ))
            .unwrap_err()
            .status
            .as_u16()
        };
        assert_eq!(status("text/plain", GOOD), 415);
        assert_eq!(status("application/json", "{"), 400);
        for body in [
            r#"{"name":"S","email":"s@example.test","message":"x"}"#,
            r#"{"name":"Sam","message":"x"}"#,
            r#"{"name":"Sam","email":"a@b@c.test","message":"x"}"#,
            r#"{"name":"Sam","email":"a@b.test,c@d.test","message":"x"}"#,
            r#"{"name":"Sam","phone":"call me","message":"x"}"#,
            r#"{"name":"Sam\nBcc: x","email":"s@example.test","message":"x"}"#,
            r#"{"name":"Sam","email":"s@example.test","message":" "}"#,
        ] {
            assert_eq!(status("application/json", body), 422, "{body}");
        }
    }

    /// An outside service that is down.
    struct Down;

    impl Mailer for Down {
        async fn send(&self, _: &Email) -> Result<(), SiteError> {
            Err(SiteError::backend("mail is down"))
        }
    }

    impl Turnstile for Down {
        async fn verify(&self, _: &str, _: Option<&str>) -> Result<bool, SiteError> {
            Err(SiteError::backend("siteverify is down"))
        }
    }

    #[test]
    fn a_service_that_is_down_gives_the_address_to_write_to() {
        let checks: [ByMode<Down, Token>; 2] = [ByMode::Live(Down), ByMode::Preview(Token)];
        for turnstile in &checks {
            let problem = block(enquiry(
                post("application/json", GOOD),
                &config(),
                Some(&Down),
                Some(turnstile),
            ))
            .unwrap_err();
            assert_eq!(problem.status, 503);
            assert!(problem.detail.contains("owner@example.test"));
            assert!(!problem.detail.contains("down"), "{}", problem.detail);
        }
    }
}
