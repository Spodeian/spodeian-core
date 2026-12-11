//! Passkey sign-in (plan §15.8). No passwords, so none to store, leak or reset.
//!
//! A project declares in `SITE.api` four public `POST` routes with the ids
//! [`REGISTER_START`], [`REGISTER_FINISH`], [`SIGN_IN_START`] and [`SIGN_IN_FINISH`], and
//! four `Auth::Session` routes: [`ME`] and [`SESSIONS`] (`GET`), [`SIGN_OUT`] and
//! [`END_SESSION`] (`POST`). It applies the D1 migrations in `migrations/accounts`, patches `webauthn-rs-core` (see
//! `vendor/webauthn-rs-core/PATCH.md`) and calls [`Passkeys::mount`].
//!
//! A session is a random token in a `__Host-` cookie; only its SHA-256 is stored. Another
//! site cannot use it: the cookie is `SameSite=Lax` and the router checks `Origin`.
//! shortcut: sessions end 30 days after sign-in, however recently they were used.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build | worker | native**

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use http::{HeaderValue, StatusCode, header};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use web_time::{SystemTime, UNIX_EPOCH};
use webauthn_rs::prelude::{
    Passkey, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, Url, Uuid, Webauthn, WebauthnBuilder,
};

use super::{LocalFuture, Problem, Request, Response, Router, Sessions, SignedIn, json};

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
/// Route id: who is signed in.
pub const ME: &str = "me";
/// Route id: ends this session.
pub const SIGN_OUT: &str = "sign-out";
/// Route id: the account's sessions.
pub const SESSIONS: &str = "sessions";
/// Route id: takes `{"session"}` and ends that one.
pub const END_SESSION: &str = "end-session";

const COOKIE: &str = "__Host-session";
const SESSION_SECONDS: u64 = 30 * 24 * 60 * 60;
/// Longest device label kept.
const LABEL_MAX: usize = 200;

/// The D1 tables passkey sign-in needs.
pub const ACCOUNTS_SCHEMA: &str = concat!(
    include_str!("../../migrations/accounts/0001_accounts.sql"),
    include_str!("../../migrations/accounts/0002_sessions.sql"),
);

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

/// One signed-in device.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// Public id, used to end it.
    pub id: String,
    /// What the browser called itself.
    pub label: String,
    /// Unix seconds.
    pub created_at: u64,
}

/// Where accounts, open challenges and sessions live.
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
    /// Starts a session for `user`, known only by the hash of its token.
    fn create_session<'a>(
        &'a self,
        token_hash: &'a str,
        user: &'a str,
        session: &'a Session,
        expires_at: u64,
    ) -> LocalFuture<'a, Result<(), String>>;
    /// Whose unexpired session has this token hash.
    fn session<'a>(
        &'a self,
        token_hash: &'a str,
        now: u64,
    ) -> LocalFuture<'a, Result<Option<SignedIn>, String>>;
    /// The unexpired sessions of `user`.
    fn sessions<'a>(
        &'a self,
        user: &'a str,
        now: u64,
    ) -> LocalFuture<'a, Result<Vec<Session>, String>>;
    /// Ends the session with this public id, only if it is `user`'s.
    fn end_session<'a>(&'a self, user: &'a str, id: &'a str)
    -> LocalFuture<'a, Result<(), String>>;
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

/// Passkey and session handlers over a store.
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

    /// Sets the handlers of the eight routes, and the router's [`Sessions`].
    #[must_use]
    pub fn mount(self, router: Router) -> Router {
        let this = Rc::new(self);
        macro_rules! on {
            ($router:expr, $id:expr, $method:ident) => {{
                let this = this.clone();
                $router.on($id, move |request| {
                    let this = this.clone();
                    async move { this.$method(request).await }
                })
            }};
        }
        let router = router.sessions(Lookup(this.clone()));
        let router = on!(router, REGISTER_START, register_start);
        let router = on!(router, REGISTER_FINISH, register_finish);
        let router = on!(router, SIGN_IN_START, sign_in_start);
        let router = on!(router, SIGN_IN_FINISH, sign_in_finish);
        let router = on!(router, ME, me);
        let router = on!(router, SIGN_OUT, sign_out);
        let router = on!(router, SESSIONS, list_sessions);
        on!(router, END_SESSION, end_session)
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
        self.sign_in_as(StatusCode::CREATED, &user, &request).await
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
        self.sign_in_as(StatusCode::OK, &user, &request).await
    }

    /// Starts a session. The token is always new, never one the browser sent, and a session
    /// the browser already had is ended rather than left live out of reach.
    async fn sign_in_as(
        &self,
        status: StatusCode,
        user: &User,
        request: &Request,
    ) -> Result<Response, Problem> {
        if let Some(old) = self.signed_in(request).await? {
            self.store
                .end_session(&old.user, &old.session)
                .await
                .map_err(storage)?;
        }
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let label = request
            .headers()
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .chars()
            .take(LABEL_MAX)
            .collect();
        let session = Session {
            id: Uuid::new_v4().simple().to_string(),
            label,
            created_at: now(),
        };
        self.store
            .create_session(&hash(&token), &user.id, &session, now() + SESSION_SECONDS)
            .await
            .map_err(storage)?;
        let mut response = signed(status, &user.id, &user.handle);
        set_cookie(&mut response, &token, SESSION_SECONDS)?;
        Ok(response)
    }

    async fn signed_in(&self, request: &Request) -> Result<Option<SignedIn>, Problem> {
        let Some(token) = token(request) else {
            return Ok(None);
        };
        self.store
            .session(&hash(token), now())
            .await
            .map_err(storage)
    }

    async fn me(&self, request: Request) -> Result<Response, Problem> {
        let me = who(&request)?;
        Ok(signed(StatusCode::OK, &me.user, &me.handle))
    }

    async fn sign_out(&self, request: Request) -> Result<Response, Problem> {
        posted(&request)?;
        let me = who(&request)?;
        self.store
            .end_session(&me.user, &me.session)
            .await
            .map_err(storage)?;
        // The browser still has to forget the account's own data:
        // `web::accounts::forget_account`.
        let mut response = signed(StatusCode::OK, &me.user, &me.handle);
        set_cookie(&mut response, "", 0)?;
        Ok(response)
    }

    async fn list_sessions(&self, request: Request) -> Result<Response, Problem> {
        let me = who(&request)?;
        let sessions = self
            .store
            .sessions(&me.user, now())
            .await
            .map_err(storage)?;
        let answer = serde_json::json!({ "current": me.session, "sessions": sessions });
        Ok(json(StatusCode::OK, &answer))
    }

    async fn end_session(&self, request: Request) -> Result<Response, Problem> {
        #[derive(Deserialize)]
        struct End {
            session: String,
        }
        posted(&request)?;
        let me = who(&request)?;
        let end: End = body(&request)?;
        self.store
            .end_session(&me.user, &end.session)
            .await
            .map_err(storage)?;
        Ok(json(StatusCode::OK, &serde_json::json!({})))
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

fn signed(status: StatusCode, user: &str, handle: &str) -> Response {
    json(
        status,
        &serde_json::json!({ "user": user, "handle": handle }),
    )
}

fn set_cookie(response: &mut Response, token: &str, seconds: u64) -> Result<(), Problem> {
    let cookie =
        format!("{COOKIE}={token}; Path=/; Max-Age={seconds}; HttpOnly; Secure; SameSite=Lax");
    let value = HeaderValue::from_str(&cookie).map_err(|_| failed())?;
    response.headers_mut().insert(header::SET_COOKIE, value);
    Ok(())
}

/// The session token the browser sent.
fn token(request: &Request) -> Option<&str> {
    request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .filter(|token| !token.is_empty())
}

fn hash(token: &str) -> String {
    use std::fmt::Write as _;
    Sha256::digest(token.as_bytes())
        .iter()
        .fold(String::new(), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// The router checks `Origin` on everything but `GET`, so a route declared as `GET` by
/// mistake must not change anything.
fn posted(request: &Request) -> Result<(), Problem> {
    if request.method() == http::Method::POST {
        Ok(())
    } else {
        Err(Problem::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "Method not allowed here.",
        ))
    }
}

fn who(request: &Request) -> Result<&SignedIn, Problem> {
    request
        .extensions()
        .get()
        .ok_or_else(|| Problem::new(StatusCode::UNAUTHORIZED, "Sign in first."))
}

/// The router's view of [`Passkeys`].
struct Lookup<S>(Rc<Passkeys<S>>);

impl<S: AccountStore + 'static> Sessions for Lookup<S> {
    fn signed_in<'a>(
        &'a self,
        request: &'a Request,
    ) -> LocalFuture<'a, Result<Option<SignedIn>, Problem>> {
        Box::pin(self.0.signed_in(request))
    }
}

/// [`AccountStore`] in memory, for tests and native tools.
///
/// **Stability: Experimental** · **Contexts: build | native**
#[derive(Debug, Default)]
pub struct MemoryAccounts {
    ceremonies: RefCell<HashMap<String, (String, u64)>>,
    users: RefCell<Vec<(User, String)>>,
    /// Token hash, user id, session, expiry.
    sessions: RefCell<Vec<(String, String, Session, u64)>>,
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

    fn create_session<'a>(
        &'a self,
        token_hash: &'a str,
        user: &'a str,
        session: &'a Session,
        expires_at: u64,
    ) -> LocalFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.sessions.borrow_mut().push((
                token_hash.to_string(),
                user.to_string(),
                session.clone(),
                expires_at,
            ));
            Ok(())
        })
    }

    fn session<'a>(
        &'a self,
        token_hash: &'a str,
        now: u64,
    ) -> LocalFuture<'a, Result<Option<SignedIn>, String>> {
        Box::pin(async move {
            let sessions = self.sessions.borrow();
            let users = self.users.borrow();
            let found = sessions
                .iter()
                .find(|(h, _, _, until)| h == token_hash && *until >= now);
            Ok(found.and_then(|(_, user, session, _)| {
                let (owner, _) = users.iter().find(|(u, _)| &u.id == user)?;
                Some(SignedIn {
                    user: owner.id.clone(),
                    handle: owner.handle.clone(),
                    session: session.id.clone(),
                })
            }))
        })
    }

    fn sessions<'a>(
        &'a self,
        user: &'a str,
        now: u64,
    ) -> LocalFuture<'a, Result<Vec<Session>, String>> {
        Box::pin(async move {
            let sessions = self.sessions.borrow();
            Ok(sessions
                .iter()
                .filter(|(_, u, _, until)| u == user && *until >= now)
                .map(|(_, _, session, _)| session.clone())
                .collect())
        })
    }

    fn end_session<'a>(
        &'a self,
        user: &'a str,
        id: &'a str,
    ) -> LocalFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.sessions
                .borrow_mut()
                .retain(|(_, u, session, _)| u != user || session.id != id);
            Ok(())
        })
    }
}

#[cfg(target_arch = "wasm32")]
mod d1 {
    use serde::Deserialize;
    use worker::{D1Database, D1PreparedStatement, wasm_bindgen::JsValue};

    use super::{AccountStore, LocalFuture, Session, SignedIn, User, now};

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

        fn create_session<'a>(
            &'a self,
            token_hash: &'a str,
            user: &'a str,
            session: &'a Session,
            expires_at: u64,
        ) -> LocalFuture<'a, Result<(), String>> {
            Box::pin(async move {
                let sweep = self.statement(
                    "DELETE FROM sessions WHERE expires_at < ?1",
                    &[JsValue::from(now() as f64)],
                )?;
                let insert = self.statement(
                    "INSERT INTO sessions (token_hash, id, user_id, label, created_at, expires_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    &[
                        token_hash.into(),
                        session.id.as_str().into(),
                        user.into(),
                        session.label.as_str().into(),
                        JsValue::from(session.created_at as f64),
                        JsValue::from(expires_at as f64),
                    ],
                )?;
                self.0.batch(vec![sweep, insert]).await.map_err(text)?;
                Ok(())
            })
        }

        fn session<'a>(
            &'a self,
            token_hash: &'a str,
            now: u64,
        ) -> LocalFuture<'a, Result<Option<SignedIn>, String>> {
            #[derive(Deserialize)]
            struct Found {
                user: String,
                handle: String,
                session: String,
            }
            Box::pin(async move {
                let found = self
                    .statement(
                        "SELECT users.id AS user, users.handle AS handle, sessions.id AS session \
                         FROM sessions JOIN users ON users.id = sessions.user_id \
                         WHERE sessions.token_hash = ?1 AND sessions.expires_at >= ?2",
                        &[token_hash.into(), JsValue::from(now as f64)],
                    )?
                    .first::<Found>(None)
                    .await
                    .map_err(text)?;
                Ok(found.map(|f| SignedIn {
                    user: f.user,
                    handle: f.handle,
                    session: f.session,
                }))
            })
        }

        fn sessions<'a>(
            &'a self,
            user: &'a str,
            now: u64,
        ) -> LocalFuture<'a, Result<Vec<Session>, String>> {
            Box::pin(async move {
                self.statement(
                    "SELECT id, label, created_at FROM sessions \
                     WHERE user_id = ?1 AND expires_at >= ?2 ORDER BY created_at",
                    &[user.into(), JsValue::from(now as f64)],
                )?
                .all()
                .await
                .and_then(|result| result.results())
                .map_err(text)
            })
        }

        fn end_session<'a>(
            &'a self,
            user: &'a str,
            id: &'a str,
        ) -> LocalFuture<'a, Result<(), String>> {
            Box::pin(async move {
                self.statement(
                    "DELETE FROM sessions WHERE user_id = ?1 AND id = ?2",
                    &[user.into(), id.into()],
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
    use crate::manifest::{ApiRoute, Auth, Limit, Method, SiteManifest, Trust};
    use crate::server::ApiMode;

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

    const fn route(id: &'static str, method: Method, path: &'static str) -> ApiRoute {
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
        api: &[
            route(ME, Method::Get, "/me"),
            route(SESSIONS, Method::Get, "/sessions"),
            route(SIGN_OUT, Method::Post, "/sign-out"),
            route(END_SESSION, Method::Post, "/end"),
        ],
        ..SiteManifest::DEFAULTS
    };

    /// Signs `handle` in and returns the cookie and the session's public id.
    fn sign_in(passkeys: &Passkeys<MemoryAccounts>, handle: &str) -> (String, String) {
        let user = User {
            id: format!("id-{handle}"),
            handle: handle.to_string(),
            passkeys: Vec::new(),
        };
        block(passkeys.store.create_user(&user, handle)).expect("stored");
        let answer = block(passkeys.sign_in_as(StatusCode::OK, &user, &Request::new(Vec::new())))
            .expect("signs in");
        let set = answer.headers()[header::SET_COOKIE].to_str().expect("text");
        for flag in [
            "__Host-session=",
            "HttpOnly",
            "Secure",
            "SameSite=Lax",
            "Path=/",
        ] {
            assert!(set.contains(flag), "{set}");
        }
        assert!(!set.contains("Domain"), "{set}");
        let cookie = set.split(';').next().expect("pair").to_string();
        let token = cookie.split_once('=').expect("value").1.to_string();
        assert!(!String::from_utf8_lossy(answer.body()).contains(&token));
        let sessions = passkeys.store.sessions.borrow();
        let (stored, _, session, _) = sessions.last().expect("stored");
        assert_ne!(stored, &token, "only the hash is kept");
        (cookie, session.id.clone())
    }

    fn call(
        router: &Router,
        method: &str,
        path: &str,
        cookie: &str,
        origin: Option<&str>,
        body: &str,
    ) -> u16 {
        let mut request = http::Request::builder()
            .method(method)
            .uri(format!("https://example.com{path}"))
            .header("host", "example.com")
            .header("cookie", cookie);
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        let request = request.body(body.as_bytes().to_vec()).expect("request");
        block(router.handle(request)).status().as_u16()
    }

    const HERE: Option<&str> = Some("https://example.com");

    #[test]
    fn only_the_live_token_of_a_session_signs_in() {
        let passkeys = passkeys();
        let (alice, alice_id) = sign_in(&passkeys, "alice");
        let (mallory, _) = sign_in(&passkeys, "mallory");
        // What a thief of the database holds, and a session that has run out.
        let leaked = format!("{COOKIE}={}", passkeys.store.sessions.borrow()[0].0);
        let old = Session {
            id: "old".into(),
            label: String::new(),
            created_at: 0,
        };
        block(
            passkeys
                .store
                .create_session(&hash("old"), "id-alice", &old, 1),
        )
        .expect("stored");
        let expired = format!("{COOKIE}=old");
        let router = passkeys.mount(Router::new(&SITE, ApiMode::Preview));
        let me = |cookie: &str| call(&router, "GET", "/me", cookie, None, "");

        assert_eq!(me(&alice), 200);
        for bad in ["", "__Host-session=", "session=guess", &leaked, &expired] {
            assert_eq!(me(bad), 401, "{bad}");
        }
        // Another account cannot end Alice's session.
        let end = serde_json::json!({ "session": alice_id }).to_string();
        assert_eq!(call(&router, "POST", "/end", &mallory, HERE, &end), 200);
        assert_eq!(me(&alice), 200);
        // After signing out the same cookie is worthless.
        assert_eq!(call(&router, "POST", "/sign-out", &alice, HERE, ""), 200);
        assert_eq!(me(&alice), 401);
        assert_eq!(me(&mallory), 200);
    }

    #[test]
    fn another_site_cannot_act_with_the_cookie() {
        let passkeys = passkeys();
        let (alice, _) = sign_in(&passkeys, "alice");
        let router = passkeys.mount(Router::new(&SITE, ApiMode::Preview));
        for origin in [Some("https://evil.example"), Some("null"), None] {
            let status = call(&router, "POST", "/sign-out", &alice, origin, "");
            assert_eq!(status, 403, "{origin:?}");
        }
        // A link or image on another site is a GET, and no GET changes anything.
        assert_eq!(call(&router, "GET", "/sign-out", &alice, None, ""), 405);
        assert_eq!(call(&router, "GET", "/me", &alice, None, ""), 200);
    }

    #[test]
    fn signing_in_again_ends_the_old_session() {
        let passkeys = passkeys();
        let (old, _) = sign_in(&passkeys, "alice");
        let again = http::Request::builder()
            .header("cookie", &old)
            .body(Vec::new())
            .expect("request");
        let bob = User {
            id: "id-bob".into(),
            handle: "bob".into(),
            passkeys: Vec::new(),
        };
        block(passkeys.store.create_user(&bob, "bob")).expect("stored");
        block(passkeys.sign_in_as(StatusCode::OK, &bob, &again)).expect("signs in");
        assert!(
            block(passkeys.signed_in(&again))
                .expect("looked up")
                .is_none()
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
