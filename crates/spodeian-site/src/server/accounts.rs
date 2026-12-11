//! Passkey sign-in (plan §15.8). No passwords, so none to store, leak or reset.
//!
//! A project declares four public `POST` routes in `SITE.api` with the ids
//! [`REGISTER_START`], [`REGISTER_FINISH`], [`SIGN_IN_START`] and [`SIGN_IN_FINISH`],
//! applies [`ACCOUNTS_SCHEMA`] as a D1 migration, patches `webauthn-rs-core` (see
//! `vendor/webauthn-rs-core/PATCH.md`) and calls [`Passkeys::mount`].
//!
//! shortcut: a successful sign-in names the account but starts no session; P12c adds them.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build | worker | native**

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use http::StatusCode;
use serde::{Deserialize, Serialize};
use web_time::{SystemTime, UNIX_EPOCH};
use webauthn_rs::prelude::{
    Passkey, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, Url, Uuid, Webauthn, WebauthnBuilder,
};

use super::{LocalFuture, Problem, Request, Response, Router, json};

/// Without the patch the Worker panics at the first ceremony, so it must not build.
const _: () = webauthn_rs_core::SPODEIAN_WASM_PATCH;

/// Route id: takes `{"handle"}`, answers `{"ceremony","options"}`.
pub const REGISTER_START: &str = "passkey-register-start";
/// Route id: takes `{"ceremony","credential"}` and creates the account.
pub const REGISTER_FINISH: &str = "passkey-register-finish";
/// Route id: takes `{"handle"}`, answers `{"ceremony","options"}`.
pub const SIGN_IN_START: &str = "passkey-sign-in-start";
/// Route id: takes `{"ceremony","credential"}` and verifies it.
pub const SIGN_IN_FINISH: &str = "passkey-sign-in-finish";

/// The D1 tables passkey sign-in needs.
pub const ACCOUNTS_SCHEMA: &str = include_str!("../../migrations/accounts/0001_accounts.sql");

/// Seconds a browser has to answer a challenge.
const CEREMONY_SECONDS: u64 = 300;

/// A stored account.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    /// Random id.
    pub id: String,
    /// The name the visitor chose.
    pub handle: String,
    /// Each passkey as JSON.
    pub passkeys: Vec<String>,
}

/// Where accounts and open challenges live.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub trait AccountStore {
    /// Keeps a challenge until `expires_at` (Unix seconds).
    fn put_ceremony<'a>(
        &'a self,
        id: &'a str,
        data: &'a str,
        expires_at: u64,
    ) -> LocalFuture<'a, Result<(), String>>;
    /// Removes and returns it unless expired. This must be atomic: a challenge is answered
    /// once, so a captured answer cannot be replayed.
    fn take_ceremony<'a>(
        &'a self,
        id: &'a str,
        now: u64,
    ) -> LocalFuture<'a, Result<Option<String>, String>>;
    /// The account with this handle.
    fn user<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<Option<User>, String>>;
    /// Creates an account with its first passkey; `false` if the handle or the credential
    /// is already registered.
    fn create_user<'a>(
        &'a self,
        user: &'a User,
        credential_id: &'a str,
    ) -> LocalFuture<'a, Result<bool, String>>;
    /// Saves a passkey whose counter or backup state changed.
    fn update_passkey<'a>(
        &'a self,
        credential_id: &'a str,
        passkey: &'a str,
    ) -> LocalFuture<'a, Result<(), String>>;
}

/// An open challenge. The browser only ever holds its id.
#[derive(Serialize, Deserialize)]
enum Ceremony {
    Register {
        user_id: String,
        handle: String,
        state: PasskeyRegistration,
    },
    SignIn {
        user_id: String,
        handle: String,
        state: PasskeyAuthentication,
    },
}

#[derive(Deserialize)]
struct Start {
    handle: String,
}

#[derive(Deserialize)]
struct Finish<C> {
    ceremony: String,
    credential: C,
}

/// The four passkey handlers over a store.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub struct Passkeys<S> {
    webauthn: Webauthn,
    store: S,
}

impl<S: AccountStore + 'static> Passkeys<S> {
    /// For pages served from `origin`, such as `https://example.com`. Passkeys are bound
    /// to its host name, so changing domains strands them.
    ///
    /// # Errors
    /// When `origin` is not a URL with a domain name.
    pub fn new(origin: &str, site_name: &str, store: S) -> Result<Self, String> {
        let url = Url::parse(origin).map_err(|e| e.to_string())?;
        let domain = url.domain().ok_or("The origin needs a domain name.")?;
        let webauthn = WebauthnBuilder::new(domain, &url)
            .map(|builder| builder.rp_name(site_name))
            .and_then(WebauthnBuilder::build)
            .map_err(|e| e.to_string())?;
        Ok(Self { webauthn, store })
    }

    /// Sets the handlers of the four routes.
    #[must_use]
    pub fn mount(self, router: Router) -> Router {
        let this = Rc::new(self);
        let (a, b, c, d) = (this.clone(), this.clone(), this.clone(), this);
        router
            .on(REGISTER_START, move |request| {
                let this = a.clone();
                async move { this.register_start(request).await }
            })
            .on(REGISTER_FINISH, move |request| {
                let this = b.clone();
                async move { this.register_finish(request).await }
            })
            .on(SIGN_IN_START, move |request| {
                let this = c.clone();
                async move { this.sign_in_start(request).await }
            })
            .on(SIGN_IN_FINISH, move |request| {
                let this = d.clone();
                async move { this.sign_in_finish(request).await }
            })
    }

    async fn register_start(&self, request: Request) -> Result<Response, Problem> {
        let handle = handle(&request)?;
        // Handles are public (profile pages), so saying one is taken reveals nothing.
        if self.store.user(&handle).await.map_err(storage)?.is_some() {
            return Err(taken());
        }
        let id = Uuid::new_v4();
        let (options, state) = self
            .webauthn
            .start_passkey_registration(id, &handle, &handle, None)
            .map_err(|_| failed())?;
        self.challenge(
            &Ceremony::Register {
                user_id: id.to_string(),
                handle,
                state,
            },
            serde_json::to_value(options),
        )
        .await
    }

    async fn register_finish(&self, request: Request) -> Result<Response, Problem> {
        let finish: Finish<RegisterPublicKeyCredential> = body(&request)?;
        let Ceremony::Register {
            user_id,
            handle,
            state,
        } = self.ceremony(&finish.ceremony).await?
        else {
            return Err(failed());
        };
        let passkey = self
            .webauthn
            .finish_passkey_registration(&finish.credential, &state)
            .map_err(refused)?;
        let user = User {
            id: user_id,
            handle,
            passkeys: vec![to_json(&passkey)?],
        };
        let credential_id = credential_id(&passkey)?;
        if !self
            .store
            .create_user(&user, &credential_id)
            .await
            .map_err(storage)?
        {
            return Err(taken());
        }
        Ok(signed(StatusCode::CREATED, &user))
    }

    async fn sign_in_start(&self, request: Request) -> Result<Response, Problem> {
        let handle = handle(&request)?;
        let user = self
            .store
            .user(&handle)
            .await
            .map_err(storage)?
            .ok_or_else(failed)?;
        let passkeys = passkeys(&user)?;
        let (options, state) = self
            .webauthn
            .start_passkey_authentication(&passkeys)
            .map_err(|_| failed())?;
        self.challenge(
            &Ceremony::SignIn {
                user_id: user.id,
                handle,
                state,
            },
            serde_json::to_value(options),
        )
        .await
    }

    async fn sign_in_finish(&self, request: Request) -> Result<Response, Problem> {
        let finish: Finish<PublicKeyCredential> = body(&request)?;
        let Ceremony::SignIn {
            user_id,
            handle,
            state,
        } = self.ceremony(&finish.ceremony).await?
        else {
            return Err(failed());
        };
        let result = self
            .webauthn
            .finish_passkey_authentication(&finish.credential, &state)
            .map_err(refused)?;
        let user = self
            .store
            .user(&handle)
            .await
            .map_err(storage)?
            .filter(|user| user.id == user_id)
            .ok_or_else(failed)?;
        for json in &user.passkeys {
            let mut passkey: Passkey =
                serde_json::from_str(json).map_err(|_| storage(String::new()))?;
            if passkey.cred_id() != result.cred_id() {
                continue;
            }
            // The library compares with the count from when the challenge was issued; a
            // sign-in since then may have raised it.
            if copied(counter(json)?, result.counter()) {
                return Err(refused("the signature counter did not advance"));
            }
            if passkey.update_credential(&result) == Some(true) {
                self.store
                    .update_passkey(&credential_id(&passkey)?, &to_json(&passkey)?)
                    .await
                    .map_err(storage)?;
            }
        }
        Ok(signed(StatusCode::OK, &user))
    }

    async fn challenge(
        &self,
        ceremony: &Ceremony,
        options: serde_json::Result<serde_json::Value>,
    ) -> Result<Response, Problem> {
        let options = options.map_err(|_| failed())?;
        let id = Uuid::new_v4().simple().to_string();
        self.store
            .put_ceremony(&id, &to_json(ceremony)?, now() + CEREMONY_SECONDS)
            .await
            .map_err(storage)?;
        let answer = serde_json::json!({ "ceremony": id, "options": options });
        Ok(json(StatusCode::OK, &answer))
    }

    async fn ceremony(&self, id: &str) -> Result<Ceremony, Problem> {
        let data = self
            .store
            .take_ceremony(id, now())
            .await
            .map_err(storage)?
            .ok_or_else(|| {
                Problem::new(StatusCode::BAD_REQUEST, "That took too long. Please retry.")
            })?;
        serde_json::from_str(&data).map_err(refused)
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn body<T: for<'de> Deserialize<'de>>(request: &Request) -> Result<T, Problem> {
    serde_json::from_slice(request.body())
        .map_err(|_| Problem::new(StatusCode::BAD_REQUEST, "The request is not understood."))
}

fn handle(request: &Request) -> Result<String, Problem> {
    let handle = body::<Start>(request)?.handle.trim().to_ascii_lowercase();
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c);
    if (3..=32).contains(&handle.len()) && handle.chars().all(allowed) {
        Ok(handle)
    } else {
        Err(Problem::new(
            StatusCode::BAD_REQUEST,
            "Use 3 to 32 letters, numbers, hyphens or underscores.",
        ))
    }
}

/// One answer for every refused ceremony, so it says nothing about why.
fn failed() -> Problem {
    Problem::new(StatusCode::UNAUTHORIZED, "The passkey was not accepted.")
}

/// [`failed`], with the reason in the Worker's log for whoever runs the site.
fn refused(error: impl std::fmt::Display) -> Problem {
    #[cfg(target_arch = "wasm32")]
    worker::console_warn!("passkey refused: {error}");
    #[cfg(not(target_arch = "wasm32"))]
    let _ = error;
    failed()
}

fn taken() -> Problem {
    Problem::new(StatusCode::CONFLICT, "That name is taken.")
}

/// The store's own message may name tables or bindings, so the caller doesn't see it.
fn storage(_: String) -> Problem {
    Problem::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "Sign-in is not available right now.",
    )
}

fn to_json<T: Serialize>(value: &T) -> Result<String, Problem> {
    serde_json::to_string(value).map_err(|_| failed())
}

fn passkeys(user: &User) -> Result<Vec<Passkey>, Problem> {
    user.passkeys
        .iter()
        .map(|json| serde_json::from_str(json).map_err(|_| storage(String::new())))
        .collect()
}

/// The signature count stored with a passkey.
fn counter(json: &str) -> Result<u64, Problem> {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|value| value["cred"]["counter"].as_u64())
        .ok_or_else(|| storage(String::new()))
}

/// A key that counts must count upwards, or two copies of it exist. Synced passkeys always
/// report 0.
fn copied(stored: u64, answered: u32) -> bool {
    stored > 0 && u64::from(answered) <= stored
}

/// The database key of a passkey: its credential id, as JSON.
fn credential_id(passkey: &Passkey) -> Result<String, Problem> {
    to_json(passkey.cred_id())
}

fn signed(status: StatusCode, user: &User) -> Response {
    json(
        status,
        &serde_json::json!({ "user": user.id, "handle": user.handle }),
    )
}

/// [`AccountStore`] in memory, for tests and native tools.
///
/// **Stability: Experimental** · **Contexts: build | native**
#[derive(Debug, Default)]
pub struct MemoryAccounts {
    ceremonies: RefCell<HashMap<String, (String, u64)>>,
    users: RefCell<Vec<(User, String)>>,
}

impl AccountStore for MemoryAccounts {
    fn put_ceremony<'a>(
        &'a self,
        id: &'a str,
        data: &'a str,
        expires_at: u64,
    ) -> LocalFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.ceremonies
                .borrow_mut()
                .insert(id.to_string(), (data.to_string(), expires_at));
            Ok(())
        })
    }

    fn take_ceremony<'a>(
        &'a self,
        id: &'a str,
        now: u64,
    ) -> LocalFuture<'a, Result<Option<String>, String>> {
        Box::pin(async move {
            let taken = self.ceremonies.borrow_mut().remove(id);
            Ok(taken.filter(|(_, until)| *until >= now).map(|(d, _)| d))
        })
    }

    fn user<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<Option<User>, String>> {
        Box::pin(async move {
            let users = self.users.borrow();
            let found = users.iter().find(|(u, _)| u.handle == handle);
            Ok(found.map(|(u, _)| u.clone()))
        })
    }

    fn create_user<'a>(
        &'a self,
        user: &'a User,
        credential_id: &'a str,
    ) -> LocalFuture<'a, Result<bool, String>> {
        Box::pin(async move {
            let mut users = self.users.borrow_mut();
            if users
                .iter()
                .any(|(u, c)| u.handle == user.handle || c == credential_id)
            {
                return Ok(false);
            }
            users.push((user.clone(), credential_id.to_string()));
            Ok(true)
        })
    }

    fn update_passkey<'a>(
        &'a self,
        credential_id: &'a str,
        passkey: &'a str,
    ) -> LocalFuture<'a, Result<(), String>> {
        Box::pin(async move {
            for (user, id) in self.users.borrow_mut().iter_mut() {
                if id == credential_id {
                    user.passkeys = vec![passkey.to_string()];
                }
            }
            Ok(())
        })
    }
}

#[cfg(target_arch = "wasm32")]
mod d1 {
    use serde::Deserialize;
    use worker::{D1Database, D1PreparedStatement, wasm_bindgen::JsValue};

    use super::{AccountStore, LocalFuture, User, now};

    /// [`AccountStore`] in D1, with the tables of [`super::ACCOUNTS_SCHEMA`].
    ///
    /// **Stability: Experimental** · **Contexts: worker**
    pub struct D1Accounts(pub D1Database);

    #[derive(Deserialize)]
    struct Data {
        data: String,
    }

    #[derive(Deserialize)]
    struct Row {
        id: String,
        data: String,
    }

    fn text(error: worker::Error) -> String {
        worker::console_error!("accounts: {error}");
        error.to_string()
    }

    impl D1Accounts {
        fn statement(&self, sql: &str, values: &[JsValue]) -> Result<D1PreparedStatement, String> {
            self.0.prepare(sql).bind(values).map_err(text)
        }
    }

    impl AccountStore for D1Accounts {
        fn put_ceremony<'a>(
            &'a self,
            id: &'a str,
            data: &'a str,
            expires_at: u64,
        ) -> LocalFuture<'a, Result<(), String>> {
            Box::pin(async move {
                let sweep = self.statement(
                    "DELETE FROM ceremonies WHERE expires_at < ?1",
                    &[JsValue::from(now() as f64)],
                )?;
                let insert = self.statement(
                    "INSERT INTO ceremonies (id, data, expires_at) VALUES (?1, ?2, ?3)",
                    &[id.into(), data.into(), JsValue::from(expires_at as f64)],
                )?;
                self.0.batch(vec![sweep, insert]).await.map_err(text)?;
                Ok(())
            })
        }

        fn take_ceremony<'a>(
            &'a self,
            id: &'a str,
            now: u64,
        ) -> LocalFuture<'a, Result<Option<String>, String>> {
            Box::pin(async move {
                let row = self
                    .statement(
                        "DELETE FROM ceremonies WHERE id = ?1 AND expires_at >= ?2 RETURNING data",
                        &[id.into(), JsValue::from(now as f64)],
                    )?
                    .first::<Data>(None)
                    .await
                    .map_err(text)?;
                Ok(row.map(|row| row.data))
            })
        }

        fn user<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<Option<User>, String>> {
            Box::pin(async move {
                let rows: Vec<Row> = self
                    .statement(
                        "SELECT users.id AS id, passkeys.data AS data FROM users \
                         JOIN passkeys ON passkeys.user_id = users.id WHERE users.handle = ?1",
                        &[handle.into()],
                    )?
                    .all()
                    .await
                    .and_then(|result| result.results())
                    .map_err(text)?;
                Ok(rows.first().map(|first| User {
                    id: first.id.clone(),
                    handle: handle.to_string(),
                    passkeys: rows.iter().map(|row| row.data.clone()).collect(),
                }))
            })
        }

        fn create_user<'a>(
            &'a self,
            user: &'a User,
            credential_id: &'a str,
        ) -> LocalFuture<'a, Result<bool, String>> {
            Box::pin(async move {
                let at = JsValue::from(now() as f64);
                let account = self.statement(
                    "INSERT INTO users (id, handle, created_at) VALUES (?1, ?2, ?3)",
                    &[
                        user.id.as_str().into(),
                        user.handle.as_str().into(),
                        at.clone(),
                    ],
                )?;
                let passkey = self.statement(
                    "INSERT INTO passkeys (credential_id, user_id, data, created_at) \
                     VALUES (?1, ?2, ?3, ?4)",
                    &[
                        credential_id.into(),
                        user.id.as_str().into(),
                        user.passkeys.first().map_or("", String::as_str).into(),
                        at,
                    ],
                )?;
                // A batch is one transaction: no account is left without a passkey.
                match self.0.batch(vec![account, passkey]).await {
                    Ok(_) => Ok(true),
                    Err(error) if error.to_string().contains("UNIQUE") => Ok(false),
                    Err(error) => Err(text(error)),
                }
            })
        }

        fn update_passkey<'a>(
            &'a self,
            credential_id: &'a str,
            passkey: &'a str,
        ) -> LocalFuture<'a, Result<(), String>> {
            Box::pin(async move {
                self.statement(
                    // Never lowers the count, whichever of two sign-ins writes last.
                    "UPDATE passkeys SET data = ?2 WHERE credential_id = ?1 AND \
                     json_extract(data, '$.cred.counter') <= json_extract(?2, '$.cred.counter')",
                    &[credential_id.into(), passkey.into()],
                )?
                .run()
                .await
                .map_err(text)?;
                Ok(())
            })
        }
    }
}
#[cfg(target_arch = "wasm32")]
pub use d1::D1Accounts;

// The full ceremonies run in `fixtures/worker-passkeys`, with Chromium's virtual passkey.
#[cfg(test)]
mod tests {
    use super::*;

    fn block<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(future)
    }

    fn post(body: serde_json::Value) -> Request {
        Request::new(body.to_string().into_bytes())
    }

    fn passkeys() -> Passkeys<MemoryAccounts> {
        Passkeys::new("https://example.com", "Test", MemoryAccounts::default()).expect("builds")
    }

    fn status(result: Result<Response, Problem>) -> u16 {
        result.map_or_else(|p| p.status.as_u16(), |r| r.status().as_u16())
    }

    #[test]
    fn a_challenge_is_answered_once() {
        let passkeys = passkeys();
        let started = block(passkeys.register_start(post(serde_json::json!({"handle": "Alice"}))))
            .expect("starts");
        let started: serde_json::Value = serde_json::from_slice(started.body()).expect("json");
        let id = started["ceremony"].as_str().expect("id");
        assert!(started["options"]["publicKey"]["challenge"].is_string());

        let first = block(passkeys.ceremony(id));
        assert!(matches!(first, Ok(Ceremony::Register { handle, .. }) if handle == "alice"));
        assert_eq!(
            block(passkeys.ceremony(id)).err().map(|p| p.status),
            Some(StatusCode::BAD_REQUEST)
        );
    }

    #[test]
    fn a_count_that_stands_still_means_a_copy() {
        assert!(!copied(0, 0), "synced passkeys never count");
        assert!(!copied(4, 5));
        assert!(copied(5, 5));
        assert!(copied(5, 0));
    }

    #[test]
    fn expired_challenges_and_bad_names_are_refused() {
        let passkeys = passkeys();
        block(passkeys.store.put_ceremony("old", "{}", 10)).expect("stored");
        assert_eq!(block(passkeys.store.take_ceremony("old", 11)), Ok(None));
        for handle in ["ab", "a b", "../etc", &"x".repeat(33)] {
            let request = post(serde_json::json!({ "handle": handle }));
            assert_eq!(status(block(passkeys.register_start(request))), 400);
        }
        let unknown = post(serde_json::json!({"handle": "nobody"}));
        assert_eq!(status(block(passkeys.sign_in_start(unknown))), 401);
    }
}
