//! Abuse limits: rate limits, Turnstile and replayed submissions (plan §12.2, §15.6).
//!
//! **Stability: Experimental**
//!
//! **Contexts: build | worker | native**

use crate::SiteError;
use std::{cell::RefCell, collections::HashMap, future::Future, pin::Pin};

use serde::{Deserialize, Serialize};

/// A future that needs no `Send` bound, boxed so these traits can be trait objects.
pub type LocalFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// Counts requests.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub trait RateLimit {
    /// Whether one more request by `key` fits within `per_minute`; `None` if it cannot tell.
    fn allow<'a>(&'a self, key: &'a str, per_minute: u32) -> LocalFuture<'a, Option<bool>>;
}

/// The stored answer of a finished submission.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    /// HTTP status.
    pub status: u16,
    /// `Content-Type` of the body.
    pub content_type: String,
    /// The body.
    pub body: String,
}

/// What is already known about an `Idempotency-Key`.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Claim {
    /// Not seen: it is now claimed, so run the request.
    New,
    /// Being handled by another request.
    Pending,
    /// Answered before.
    Done(Stored),
}

/// Remembers `Idempotency-Key`s so a double click or retry acts once.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub trait Replays {
    /// Claims `key`, or says what happened to it.
    fn claim<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Claim>;
    /// Keeps the answer, or with `None` frees the key so the caller can retry.
    fn finish<'a>(&'a self, key: &'a str, answer: Option<Stored>) -> LocalFuture<'a, ()>;
}

/// [`Replays`] in memory, for tests and native tools.
///
/// **Stability: Experimental** · **Contexts: build | native**
#[derive(Debug, Default)]
pub struct MemoryReplays(RefCell<HashMap<String, Claim>>);

impl Replays for MemoryReplays {
    fn claim<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Claim> {
        Box::pin(async move {
            let mut seen = self.0.borrow_mut();
            let known = seen.get(key).cloned();
            if known.is_none() {
                seen.insert(key.to_string(), Claim::Pending);
            }
            known.unwrap_or(Claim::New)
        })
    }

    fn finish<'a>(&'a self, key: &'a str, answer: Option<Stored>) -> LocalFuture<'a, ()> {
        Box::pin(async move {
            let mut seen = self.0.borrow_mut();
            match answer {
                Some(answer) => seen.insert(key.to_string(), Claim::Done(answer)),
                None => seen.remove(key),
            };
        })
    }
}

/// The sitekey a preview page must render: the preview secret accepts only the token this
/// sitekey produces, and rejects tokens from a real one.
pub const TURNSTILE_TEST_SITEKEY: &str = "1x00000000000000000000AA";

/// Checks a Turnstile token.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[expect(async_fn_in_trait, reason = "no `Send` bound by design (§10.4 rule 2)")]
pub trait Turnstile {
    /// Whether the token passes. `Err` means the check could not be made.
    async fn verify(&self, token: &str, ip: Option<&str>) -> Result<bool, SiteError>;
}

#[cfg(target_arch = "wasm32")]
mod cloudflare {
    use worker::{Env, Fetch, Method, Request, RequestInit, kv::KvStore};

    use super::{Claim, LocalFuture, RateLimit, Replays, Stored, Turnstile};
    use crate::SiteError;

    /// Cloudflare's published secret that passes every test token: for preview only.
    const TEST_SECRET: &str = "1x0000000000000000000000000000000AA";

    /// [`Turnstile`] through Cloudflare's `siteverify`.
    ///
    /// **Stability: Experimental** · **Contexts: worker**
    pub struct CloudflareTurnstile(String);

    impl CloudflareTurnstile {
        /// With the `TURNSTILE_SECRET` secret; `None` if unset, so live refuses requests.
        #[must_use]
        pub fn live(env: &Env) -> Option<Self> {
            let secret = env.secret("TURNSTILE_SECRET").ok()?.to_string();
            (!secret.is_empty() && secret != TEST_SECRET).then_some(Self(secret))
        }

        /// With the always-pass test secret.
        #[must_use]
        pub fn preview() -> Self {
            Self(TEST_SECRET.into())
        }
    }

    impl Turnstile for CloudflareTurnstile {
        async fn verify(&self, token: &str, ip: Option<&str>) -> Result<bool, SiteError> {
            #[derive(serde::Deserialize)]
            struct Outcome {
                success: bool,
            }
            let body = serde_json::json!({
                "secret": self.0, "response": token, "remoteip": ip,
            });
            let headers = worker::Headers::new();
            headers
                .set("content-type", "application/json")
                .map_err(SiteError::backend)?;
            let mut init = RequestInit::new();
            init.with_method(Method::Post)
                .with_headers(headers)
                .with_body(Some(body.to_string().into()));
            let request = Request::new_with_init(
                "https://challenges.cloudflare.com/turnstile/v0/siteverify",
                &init,
            )
            .map_err(SiteError::backend)?;
            let mut response = Fetch::Request(request)
                .send()
                .await
                .map_err(SiteError::backend)?;
            let outcome: Outcome = response.json().await.map_err(SiteError::backend)?;
            Ok(outcome.success)
        }
    }

    /// [`RateLimit`] through the Workers rate-limiting binding. The binding fixes its own
    /// limit, so `wrangler.toml` needs one named `RATE_<per_minute>` for each rate in `SITE.api`.
    ///
    /// **Stability: Experimental** · **Contexts: worker**
    pub struct CloudflareRateLimit(pub Env);

    impl RateLimit for CloudflareRateLimit {
        fn allow<'a>(&'a self, key: &'a str, per_minute: u32) -> LocalFuture<'a, Option<bool>> {
            Box::pin(async move {
                let outcome = match self.0.rate_limiter(&format!("RATE_{per_minute}")) {
                    Ok(limiter) => limiter.limit(key.to_string()).await,
                    Err(err) => Err(err),
                };
                outcome
                    .map(|o| o.success)
                    .map_err(|err| worker::console_error!("rate limiter unavailable: {err}"))
                    .ok()
            })
        }
    }

    /// [`Replays`] in KV, kept for a day.
    ///
    /// **Stability: Experimental** · **Contexts: worker**
    // shortcut: KV is not atomic, so two requests in the same instant can both run; use a
    // Durable Object or a D1 unique key before a route takes money (P12).
    pub struct KvReplays(pub KvStore);

    impl KvReplays {
        async fn put(&self, key: &str, claim: &Claim, seconds: u64) -> Result<(), SiteError> {
            let value = serde_json::to_string(claim).map_err(SiteError::backend)?;
            self.0
                .put(key, value)
                .map_err(SiteError::backend)?
                .expiration_ttl(seconds)
                .execute()
                .await
                .map_err(SiteError::backend)
        }
    }

    impl Replays for KvReplays {
        fn claim<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Claim> {
            Box::pin(async move {
                match self.0.get(key).json::<Claim>().await {
                    Ok(Some(known)) => known,
                    _ => {
                        // 60 s is KV's shortest life: a crashed request frees the key then.
                        if let Err(err) = self.put(key, &Claim::Pending, 60).await {
                            worker::console_error!("replay store unavailable: {err}");
                        }
                        Claim::New
                    }
                }
            })
        }

        fn finish<'a>(&'a self, key: &'a str, answer: Option<Stored>) -> LocalFuture<'a, ()> {
            Box::pin(async move {
                let result = match answer {
                    Some(answer) => self.put(key, &Claim::Done(answer), 24 * 60 * 60).await,
                    None => self.0.delete(key).await.map_err(SiteError::backend),
                };
                if let Err(err) = result {
                    worker::console_error!("replay store unavailable: {err}");
                }
            })
        }
    }
}
#[cfg(target_arch = "wasm32")]
pub use cloudflare::{CloudflareRateLimit, CloudflareTurnstile, KvReplays};
