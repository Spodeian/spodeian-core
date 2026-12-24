//! Passkey sign-in (plan §15.8). No passwords, so none to store, leak or reset.
//!
//! A project declares in `SITE.api` four public `POST` routes with the ids
//! [`REGISTER_START`], [`REGISTER_FINISH`], [`SIGN_IN_START`] and [`SIGN_IN_FINISH`], and
//! six `Auth::Session` routes: [`ME`], [`SESSIONS`] and [`EXPORT`] (`GET`), [`SIGN_OUT`],
//! [`END_SESSION`] and [`DELETE_ACCOUNT`] (`POST`). It applies the D1 migrations in `migrations/accounts`, patches `webauthn-rs-core` (see
//! `vendor/webauthn-rs-core/PATCH.md`) and calls [`Passkeys::mount`].
//!
//! Emailed links are the fallback ([`Passkeys::email_links`], with two more public `POST`
//! routes, [`LINK_START`] and [`LINK_FINISH`]). A link is `{origin}{page}#{token}.{address}`
//! (the address percent-encoded): the part after `#` never reaches a server, so a mail scanner
//! opening it uses nothing up, and the page signs in only when the visitor presses its button,
//! by posting the token and the address it showed. The address must be the one the link was
//! mailed to, so a link someone else asked for cannot pass as one for the visitor's own.
//!
//! A session is a random token in a `__Host-` cookie; only its SHA-256 is stored. Another
//! site cannot use it: the cookie is `SameSite=Lax` and the router checks `Origin`.
//! shortcut: sessions end 30 days after sign-in, however recently they were used.
//!
//! **Stability: Experimental**
//!
//! **Contexts: build | worker | native**

use crate::SiteError;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use http::{HeaderValue, StatusCode, header};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use web_time::{SystemTime, UNIX_EPOCH};
use webauthn_rs::prelude::{
    Passkey, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, Url, Uuid, Webauthn, WebauthnBuilder,
};

use super::enquiry::plausible_email;
use super::{
    Email, LocalFuture, Mailer, Problem, Request, Response, Router, Sessions, SignedIn, Turnstile,
    client_ip, json,
};

/// Without the patch the Worker panics at the first ceremony, so it must not build.
const _: () = webauthn_rs_core::SPODEIAN_WASM_PATCH;

/// Route id: takes `{"handle","cf-turnstile-response"}`, answers `{"ceremony","options"}`.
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
/// Route id: everything held about the signed-in account, as a download.
pub const EXPORT: &str = "export";
/// Route id: takes `{"handle"}`, the account's own, and deletes the account.
pub const DELETE_ACCOUNT: &str = "delete-account";

/// Route id: takes `{"email","handle"?,"cf-turnstile-response"}` and mails a sign-in link.
pub const LINK_START: &str = "email-link-start";
/// Route id: takes `{"token","email"}` from the link; refused unless `email` is its address.
pub const LINK_FINISH: &str = "email-link-finish";

const LINK_SECONDS: u64 = 15 * 60;
/// One link per address in this time, so nobody's inbox can be flooded.
const MAIL_EVERY_SECONDS: u64 = 60;
const COOKIE: &str = "__Host-session";
const SESSION_SECONDS: u64 = 30 * 24 * 60 * 60;
/// Longest device label kept.
const LABEL_MAX: usize = 200;
/// Deleting needs a sign-in this recent, so a session someone else found cannot erase the account.
const FRESH_SECONDS: u64 = 10 * 60;

/// The D1 tables passkey sign-in needs.
pub const ACCOUNTS_SCHEMA: &str = concat!(
    include_str!("../../migrations/accounts/0001_accounts.sql"),
    include_str!("../../migrations/accounts/0002_sessions.sql"),
    include_str!("../../migrations/accounts/0003_email.sql"),
    include_str!("../../migrations/accounts/0004_profiles.sql"),
    include_str!("../../migrations/accounts/0005_moderation.sql"),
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

/// What is held about an account in this module's tables.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// Random id.
    pub id: String,
    /// The name the visitor chose.
    pub handle: String,
    /// The address proved by a sign-in link, if any.
    pub email: Option<String>,
    /// Unix seconds; 0 in [`MemoryAccounts`], which does not keep it.
    pub created_at: u64,
    /// Each passkey as JSON: its public key and counter, nothing secret.
    pub passkeys: Vec<String>,
}

/// Something other than this module that holds a member's data, such as profiles or uploads.
/// Register one with [`Passkeys::holds`] so export includes it and deletion removes it.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub trait UserData {
    /// Its key in the export.
    fn name(&self) -> &'static str;
    /// Everything it holds about `user`.
    fn export<'a>(&'a self, user: &'a str)
    -> LocalFuture<'a, Result<serde_json::Value, SiteError>>;
    /// Removes it all, files included. Called again after a failure, so it must cope with
    /// having already removed some or all of it.
    fn erase<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>>;
    /// The account `user`, named `handle`, is gone: removes what a request that was already
    /// running saved after [`erase`](Self::erase). It erases again unless overridden, which a
    /// holder must do if its data cannot be found by `user` once the account has gone.
    /// `handle` may have a new owner by now.
    fn account_deleted<'a>(
        &'a self,
        user: &'a str,
        _handle: &'a str,
    ) -> LocalFuture<'a, Result<(), SiteError>> {
        self.erase(user)
    }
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
    ) -> LocalFuture<'a, Result<(), SiteError>>;
    /// Removes and returns it unless expired. This must be atomic: a challenge is answered
    /// once, so a captured answer cannot be replayed.
    fn take_ceremony<'a>(
        &'a self,
        id: &'a str,
        now: u64,
    ) -> LocalFuture<'a, Result<Option<String>, SiteError>>;
    /// The account with this handle.
    fn user<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<Option<User>, SiteError>>;
    /// Creates an account with its first passkey; `false` if the handle or the credential
    /// is already registered.
    fn create_user<'a>(
        &'a self,
        user: &'a User,
        credential_id: &'a str,
    ) -> LocalFuture<'a, Result<bool, SiteError>>;
    /// Saves a passkey whose counter or backup state changed.
    fn update_passkey<'a>(
        &'a self,
        credential_id: &'a str,
        passkey: &'a str,
    ) -> LocalFuture<'a, Result<(), SiteError>>;
    /// Starts a session for `user`, known only by the hash of its token.
    fn create_session<'a>(
        &'a self,
        token_hash: &'a str,
        user: &'a str,
        session: &'a Session,
        expires_at: u64,
    ) -> LocalFuture<'a, Result<(), SiteError>>;
    /// Whose unexpired session has this token hash.
    fn session<'a>(
        &'a self,
        token_hash: &'a str,
        now: u64,
    ) -> LocalFuture<'a, Result<Option<SignedIn>, SiteError>>;
    /// The unexpired sessions of `user`.
    fn sessions<'a>(
        &'a self,
        user: &'a str,
        now: u64,
    ) -> LocalFuture<'a, Result<Vec<Session>, SiteError>>;
    /// Ends the session with this public id, only if it is `user`'s.
    fn end_session<'a>(
        &'a self,
        user: &'a str,
        id: &'a str,
    ) -> LocalFuture<'a, Result<(), SiteError>>;
    /// Takes `key` until `expires_at`; `false` if it is already taken. Atomic.
    fn claim<'a>(
        &'a self,
        key: &'a str,
        now: u64,
        expires_at: u64,
    ) -> LocalFuture<'a, Result<bool, SiteError>>;
    /// The account with this proven address; its passkeys are not needed.
    fn user_by_email<'a>(
        &'a self,
        email: &'a str,
    ) -> LocalFuture<'a, Result<Option<User>, SiteError>>;
    /// Creates an account without a passkey; `false` if the handle or address is in use.
    fn create_email_user<'a>(
        &'a self,
        user: &'a User,
        email: &'a str,
    ) -> LocalFuture<'a, Result<bool, SiteError>>;
    /// What this store holds about `user`.
    fn account<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Account>, SiteError>>;
    /// Removes the account, its passkeys and its sessions together; nothing if it is gone.
    fn delete_user<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>>;
    /// Adds an address to an account that has none; `false` if the account has another, or
    /// another account has this one. Never replaces: a stolen session must not move an
    /// account to the thief's address.
    fn add_email<'a>(
        &'a self,
        user: &'a str,
        email: &'a str,
    ) -> LocalFuture<'a, Result<bool, SiteError>>;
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
    Link {
        email: String,
        handle: Option<String>,
        /// The signed-in account that asked to add this address.
        add_to: Option<String>,
    },
}

#[derive(Deserialize)]
struct Start {
    handle: String,
}

/// The token the Turnstile widget adds.
#[derive(Deserialize)]
struct Widget {
    #[serde(default, rename = "cf-turnstile-response")]
    token: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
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
    origin: String,
    site_name: String,
    mail: Option<Mail>,
    human: Human,
    holders: Vec<Box<dyn UserData>>,
}

type Human = Box<dyn Fn(String, Option<String>) -> LocalFuture<'static, Result<bool, SiteError>>>;

struct Mail {
    from: String,
    page: String,
    send: Box<dyn Fn(Email) -> LocalFuture<'static, Result<(), SiteError>>>,
}

impl<S: AccountStore + 'static> Passkeys<S> {
    /// For pages served from `origin`, such as `https://example.com`. Passkeys are bound
    /// to its host name, so changing domains strands them. `turnstile` guards the two
    /// routes anyone can use to create accounts or send mail; pick the live or preview one
    /// with [`ByMode`](super::ByMode). With `None` (not configured) those two refuse and
    /// existing members still sign in with their passkeys.
    ///
    /// # Errors
    /// When `origin` is not a URL with a domain name.
    pub fn new<T: Turnstile + 'static>(
        origin: &str,
        site_name: &str,
        store: S,
        turnstile: Option<T>,
    ) -> Result<Self, SiteError> {
        let turnstile = turnstile.map(Rc::new);
        let url = Url::parse(origin).map_err(|e| SiteError::Config(e.to_string()))?;
        let domain = url
            .domain()
            .ok_or_else(|| SiteError::Config("The origin needs a domain name.".into()))?;
        let webauthn = WebauthnBuilder::new(domain, &url)
            .map(|builder| builder.rp_name(site_name))
            .and_then(WebauthnBuilder::build)
            .map_err(SiteError::backend)?;
        Ok(Self {
            webauthn,
            store,
            origin: url.origin().ascii_serialization(),
            site_name: site_name.to_string(),
            mail: None,
            holders: Vec::new(),
            human: Box::new(move |token, ip| {
                let turnstile = turnstile.clone();
                Box::pin(async move {
                    match turnstile {
                        Some(turnstile) => turnstile.verify(&token, ip.as_deref()).await,
                        None => Err(SiteError::Config("Turnstile is not configured".into())),
                    }
                })
            }),
        })
    }

    /// Turns on emailed links: sent from `from`, pointing at the site's `page` (such as
    /// `"/sign-in"`). Pick the live or preview mailer with [`ByMode`](super::ByMode).
    #[must_use]
    pub fn email_links<M: Mailer + 'static>(mut self, from: &str, page: &str, mailer: M) -> Self {
        let mailer = Rc::new(mailer);
        self.mail = Some(Mail {
            from: from.to_string(),
            page: page.to_string(),
            send: Box::new(move |email| {
                let mailer = mailer.clone();
                Box::pin(async move { mailer.send(&email).await })
            }),
        });
        self
    }

    /// Includes `holder`'s data in the export and has deletion remove it.
    #[must_use]
    pub fn holds(mut self, holder: impl UserData + 'static) -> Self {
        assert_ne!(holder.name(), "account", "that name is the module's own");
        self.holders.push(Box::new(holder));
        self
    }

    /// Mounts the routes on `router`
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
        let router = on!(router, END_SESSION, end_session);
        let router = on!(router, EXPORT, export);
        let router = on!(router, DELETE_ACCOUNT, delete_account);
        let router = on!(router, LINK_START, link_start);
        on!(router, LINK_FINISH, link_finish)
    }

    /// Refuses a request without a good Turnstile token.
    async fn human(&self, request: &Request) -> Result<(), Problem> {
        let token = body::<Widget>(request)?.token;
        let ip = client_ip(request).map(str::to_string);
        if (self.human)(token, ip).await.map_err(storage)? {
            return Ok(());
        }
        Err(Problem::new(
            StatusCode::FORBIDDEN,
            "The human check failed. Please try again.",
        ))
    }

    async fn register_start(&self, request: Request) -> Result<Response, Problem> {
        let handle = handle(&request)?;
        // Handles are public (profile pages), so saying one is taken reveals nothing.
        if self.store.user(&handle).await.map_err(storage)?.is_some() {
            return Err(taken());
        }
        // After the checks above: a token works once, so a taken name must not use it up.
        self.human(&request).await?;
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
        // The library accepts an empty list, which would ask the browser for any passkey.
        if passkeys.is_empty() {
            return Err(failed());
        }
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
            let mut passkey: Passkey = serde_json::from_str(json).map_err(|_| unavailable())?; // no-cover: only a corrupt stored passkey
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

    async fn link_start(&self, request: Request) -> Result<Response, Problem> {
        #[derive(Deserialize)]
        struct Ask {
            email: String,
            handle: Option<String>,
        }
        let mail = self.mail.as_ref().ok_or_else(unavailable)?;
        let ask: Ask = body(&request)?;
        let email = ask.email.trim().to_lowercase();
        // Printable ASCII only: the sign-in page shows the address so the visitor can tell a
        // link for someone else's account, and bidi controls, invisible characters and
        // look-alike letters would let one pass for theirs.
        // shortcut: refuses internationalised addresses; allow them shown as punycode if a site needs them.
        if !plausible_email(&email) || !email.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Problem::new(
                StatusCode::BAD_REQUEST,
                "Please give a valid email address.",
            ));
        }
        let handle = ask.handle.as_deref().map(valid_handle).transpose()?;
        self.human(&request).await?;
        // The same answer whether or not the address has an account, and when throttled.
        let sent = json(StatusCode::OK, &serde_json::json!({}));
        let key = format!("mail:{}", hash(&email));
        let free = self
            .store
            .claim(&key, now(), now() + MAIL_EVERY_SECONDS)
            .await
            .map_err(storage)?;
        if !free {
            return Ok(sent);
        }
        let encoded_email = form_urlencoded::byte_serialize(email.as_bytes()).collect::<String>();
        let token = SecretString::new(format!("{}.{encoded_email}", random_token()));
        let token_hash = hash(token.expose());
        let ceremony = Ceremony::Link {
            email: email.clone(),
            handle,
            add_to: self.signed_in(&request).await?.map(|me| me.user),
        };
        self.store
            .put_ceremony(&token_hash, &to_json(&ceremony)?, now() + LINK_SECONDS)
            .await
            .map_err(storage)?;
        let link = token.expose();
        let text = format!(
            "Sign in to {name}:\n\n{origin}{page}#{link}\n\nThe link works once, for 15 \
             minutes. If you did not ask for it, ignore this email.\n",
            name = self.site_name,
            origin = self.origin,
            page = mail.page,
        );
        (mail.send)(Email {
            from: mail.from.clone(),
            to: email,
            reply_to: None,
            subject: format!("Your sign-in link for {}", self.site_name),
            text,
        })
        .await
        .map_err(storage)?;
        Ok(sent)
    }

    async fn link_finish(&self, request: Request) -> Result<Response, Problem> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Open {
            token: String,
            /// The address the page showed the visitor.
            email: String,
        }
        let open: Open = body(&request)?;
        let token = format!(
            "{}.{}",
            open.token,
            form_urlencoded::byte_serialize(open.email.as_bytes()).collect::<String>()
        );
        // The address is part of the stored name, so another address finds nothing and the
        // link stays usable by the visitor it was mailed to.
        let Ceremony::Link {
            email,
            handle,
            add_to,
        } = self.ceremony(&token).await?
        else {
            return Err(failed());
        };
        if let Some(user) = add_to {
            // Only in the browser that asked: otherwise someone could mail you a link that
            // ties your address to their account.
            let me = self
                .signed_in(&request)
                .await?
                .filter(|me| me.user == user)
                .ok_or_else(|| {
                    Problem::new(
                        StatusCode::UNAUTHORIZED,
                        "Open the link in the browser where you asked for it.",
                    )
                })?;
            if !self
                .store
                .add_email(&me.user, &email)
                .await
                .map_err(storage)?
            {
                return Err(Problem::new(
                    StatusCode::CONFLICT,
                    "That address cannot be added to this account.",
                ));
            }
            return Ok(signed(StatusCode::OK, &me.user, &me.handle));
        }
        let account = self.store.user_by_email(&email).await.map_err(storage)?;
        // A link someone else sent must not swap a signed-in visitor into their account. A
        // signed-out visitor is shown the link's address before its button posts (P12-3).
        if let Some(me) = self.signed_in(&request).await?
            && account.as_ref().is_none_or(|user| user.id != me.user)
        {
            return Err(Problem::new(
                StatusCode::CONFLICT,
                "You are signed in to another account. Sign out first.",
            ));
        }
        if let Some(user) = account {
            return self.sign_in_as(StatusCode::OK, &user, &request).await;
        }
        let handle = handle.ok_or_else(|| {
            Problem::new(
                StatusCode::NOT_FOUND,
                "No account uses this address. Register with a name.",
            )
        })?;
        let user = User {
            id: Uuid::new_v4().to_string(),
            handle,
            passkeys: Vec::new(),
        };
        if !self
            .store
            .create_email_user(&user, &email)
            .await
            .map_err(storage)?
        {
            return Err(taken());
        }
        self.sign_in_as(StatusCode::CREATED, &user, &request).await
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
        let token = SecretString::new(random_token());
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
        let token_hash = hash(token.expose());
        self.store
            .create_session(&token_hash, &user.id, &session, now() + SESSION_SECONDS)
            .await
            .map_err(storage)?;
        let mut response = signed(status, &user.id, &user.handle);
        set_cookie(&mut response, token.expose(), SESSION_SECONDS)?;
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

    async fn export(&self, request: Request) -> Result<Response, Problem> {
        let me = who(&request)?;
        let account = self
            .store
            .account(&me.user)
            .await
            .map_err(storage)?
            .ok_or_else(|| Problem::new(StatusCode::UNAUTHORIZED, "Sign in first."))?;
        let sessions = self
            .store
            .sessions(&me.user, now())
            .await
            .map_err(storage)?;
        let passkeys: Vec<serde_json::Value> = account
            .passkeys
            .iter()
            .map(|p| serde_json::from_str(p).unwrap_or_else(|_| p.clone().into()))
            .collect();
        let mut everything = serde_json::json!({
            "account": {
                "id": account.id,
                "handle": account.handle,
                "email": account.email,
                "created_at": account.created_at,
                "passkeys": passkeys,
                "sessions": sessions,
            },
        });
        for holder in &self.holders {
            let held = holder.export(&me.user).await.map_err(storage)?;
            everything[holder.name()] = held;
        }
        let mut response = json(StatusCode::OK, &everything);
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; filename=\"my-data.json\""),
        );
        Ok(response)
    }

    async fn delete_account(&self, request: Request) -> Result<Response, Problem> {
        posted(&request)?;
        let me = who(&request)?;
        // Typing the name guards against a stray click; the Origin check already guards
        // against other sites.
        if valid_handle(&body::<Start>(&request)?.handle)? != me.handle {
            return Err(Problem::new(
                StatusCode::BAD_REQUEST,
                "Type your own name to delete the account.",
            ));
        }
        let sessions = self
            .store
            .sessions(&me.user, now())
            .await
            .map_err(storage)?;
        let fresh = sessions
            .iter()
            .any(|s| s.id == me.session && now().saturating_sub(s.created_at) <= FRESH_SECONDS);
        if !fresh {
            return Err(Problem::new(
                StatusCode::UNAUTHORIZED,
                "Sign in again to delete the account.",
            ));
        }
        // Every device signs out first, so none can add data while it is being erased.
        // Holders next and the account last: a failure leaves a member who can sign in and
        // ask again, never files nobody can reach.
        for session in &sessions {
            self.store
                .end_session(&me.user, &session.id)
                .await
                .map_err(storage)?;
        }
        for holder in &self.holders {
            holder.erase(&me.user).await.map_err(storage)?;
        }
        self.store.delete_user(&me.user).await.map_err(storage)?;
        // An edit that was already running may have saved something since `erase`. The account
        // is gone, so a failure here is not the member's to retry: the stores log it, and
        // `Profiles::republish_all` removes a profile's leftover files.
        for holder in &self.holders {
            let _ = holder.account_deleted(&me.user, &me.handle).await;
        }
        // The browser still has to forget the account's own data:
        // `web::accounts::forget_account`.
        let mut response = json(StatusCode::OK, &serde_json::json!({ "deleted": true }));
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
        #[serde(deny_unknown_fields)]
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
            .put_ceremony(&hash(&id), &to_json(ceremony)?, now() + CEREMONY_SECONDS)
            .await
            .map_err(storage)?;
        let answer = serde_json::json!({ "ceremony": id, "options": options });
        Ok(json(StatusCode::OK, &answer))
    }

    /// Takes the challenge a client names. Stored under the name's hash, so no name a
    /// client sends can reach the other rows kept beside them (the mail throttle).
    async fn ceremony(&self, id: &str) -> Result<Ceremony, Problem> {
        let data = self
            .store
            .take_ceremony(&hash(id), now())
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
    valid_handle(&body::<Start>(request)?.handle)
}

pub(super) fn valid_handle(handle: &str) -> Result<String, Problem> {
    let handle = handle.trim().to_ascii_lowercase();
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
fn storage(why: SiteError) -> Problem {
    super::log_failure("accounts", &why);
    unavailable()
}

fn unavailable() -> Problem {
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
        .map(|json| serde_json::from_str(json).map_err(|_| unavailable()))
        .collect()
}

/// The signature count stored with a passkey.
fn counter(json: &str) -> Result<u64, Problem> {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|value| value["cred"]["counter"].as_u64())
        .ok_or_else(unavailable) // no-cover: only a passkey the library cannot read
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

/// 244 random bits.
fn random_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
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

/// Zeroizing, redacted-`Debug` wrapper for bearer tokens and secrets.
///
/// Intentionally does not implement `Serialize` or `Display`.
struct SecretString(String);

impl SecretString {
    /// Wraps a sensitive string so it is zeroized when dropped.
    #[must_use]
    fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Borrows the underlying secret value for a single boundary call.
    #[must_use]
    fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

fn ct_eq_str(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq as _;
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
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
    /// User id to address.
    emails: RefCell<HashMap<String, String>>,
}

impl AccountStore for MemoryAccounts {
    fn put_ceremony<'a>(
        &'a self,
        id: &'a str,
        data: &'a str,
        expires_at: u64,
    ) -> LocalFuture<'a, Result<(), SiteError>> {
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
    ) -> LocalFuture<'a, Result<Option<String>, SiteError>> {
        Box::pin(async move {
            let taken = self.ceremonies.borrow_mut().remove(id);
            Ok(taken.filter(|(_, until)| *until >= now).map(|(d, _)| d))
        })
    }

    fn user<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<Option<User>, SiteError>> {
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
    ) -> LocalFuture<'a, Result<bool, SiteError>> {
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
    ) -> LocalFuture<'a, Result<(), SiteError>> {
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
    ) -> LocalFuture<'a, Result<(), SiteError>> {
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
    ) -> LocalFuture<'a, Result<Option<SignedIn>, SiteError>> {
        Box::pin(async move {
            let sessions = self.sessions.borrow();
            let users = self.users.borrow();
            let found = sessions
                .iter()
                .find(|(h, _, _, until)| ct_eq_str(h, token_hash) && *until >= now);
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
    ) -> LocalFuture<'a, Result<Vec<Session>, SiteError>> {
        Box::pin(async move {
            let sessions = self.sessions.borrow();
            Ok(sessions
                .iter()
                .filter(|(_, u, _, until)| u == user && *until >= now)
                .map(|(_, _, session, _)| session.clone())
                .collect())
        })
    }

    fn account<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Account>, SiteError>> {
        Box::pin(async move {
            Ok(self
                .users
                .borrow()
                .iter()
                .find(|(u, _)| u.id == user)
                .map(|(u, _)| Account {
                    id: u.id.clone(),
                    handle: u.handle.clone(),
                    email: self.emails.borrow().get(user).cloned(),
                    created_at: 0,
                    passkeys: u.passkeys.clone(),
                }))
        })
    }

    fn delete_user<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            self.users.borrow_mut().retain(|(u, _)| u.id != user);
            self.sessions.borrow_mut().retain(|(_, u, _, _)| u != user);
            self.emails.borrow_mut().remove(user);
            Ok(())
        })
    }

    fn end_session<'a>(
        &'a self,
        user: &'a str,
        id: &'a str,
    ) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            self.sessions
                .borrow_mut()
                .retain(|(_, u, session, _)| u != user || session.id != id);
            Ok(())
        })
    }

    fn claim<'a>(
        &'a self,
        key: &'a str,
        now: u64,
        expires_at: u64,
    ) -> LocalFuture<'a, Result<bool, SiteError>> {
        Box::pin(async move {
            let mut ceremonies = self.ceremonies.borrow_mut();
            if ceremonies.get(key).is_some_and(|(_, until)| *until >= now) {
                return Ok(false);
            }
            ceremonies.insert(key.to_string(), (String::new(), expires_at));
            Ok(true)
        })
    }

    fn user_by_email<'a>(
        &'a self,
        email: &'a str,
    ) -> LocalFuture<'a, Result<Option<User>, SiteError>> {
        Box::pin(async move {
            let emails = self.emails.borrow();
            let users = self.users.borrow();
            Ok(users
                .iter()
                .find(|(u, _)| emails.get(&u.id).is_some_and(|e| e == email))
                .map(|(u, _)| u.clone()))
        })
    }

    fn create_email_user<'a>(
        &'a self,
        user: &'a User,
        email: &'a str,
    ) -> LocalFuture<'a, Result<bool, SiteError>> {
        Box::pin(async move {
            let mut users = self.users.borrow_mut();
            let mut emails = self.emails.borrow_mut();
            if users.iter().any(|(u, _)| u.handle == user.handle)
                || emails.values().any(|e| e == email)
            {
                return Ok(false);
            }
            users.push((user.clone(), String::new()));
            emails.insert(user.id.clone(), email.to_string());
            Ok(true)
        })
    }

    fn add_email<'a>(
        &'a self,
        user: &'a str,
        email: &'a str,
    ) -> LocalFuture<'a, Result<bool, SiteError>> {
        Box::pin(async move {
            let mut emails = self.emails.borrow_mut();
            let other = emails.iter().any(|(u, e)| u != user && e == email);
            if other || emails.get(user).is_some_and(|e| e != email) {
                return Ok(false);
            }
            emails.insert(user.to_string(), email.to_string());
            Ok(true)
        })
    }
}

#[cfg(target_arch = "wasm32")]
mod d1 {
    use serde::Deserialize;
    use worker::{D1Database, D1PreparedStatement, wasm_bindgen::JsValue};

    use super::{Account, AccountStore, LocalFuture, Session, SignedIn, User, now};
    use crate::SiteError;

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
        data: Option<String>,
    }

    #[derive(Deserialize)]
    struct AccountRow {
        id: String,
        handle: String,
        email: Option<String>,
        created_at: u64,
    }

    #[derive(Deserialize)]
    struct Id {
        id: String,
    }

    fn text(error: worker::Error) -> SiteError {
        worker::console_error!("accounts: {error}");
        SiteError::backend(error)
    }

    impl D1Accounts {
        fn statement(
            &self,
            sql: &str,
            values: &[JsValue],
        ) -> Result<D1PreparedStatement, SiteError> {
            self.0.prepare(sql).bind(values).map_err(text)
        }
    }

    impl AccountStore for D1Accounts {
        fn put_ceremony<'a>(
            &'a self,
            id: &'a str,
            data: &'a str,
            expires_at: u64,
        ) -> LocalFuture<'a, Result<(), SiteError>> {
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
        ) -> LocalFuture<'a, Result<Option<String>, SiteError>> {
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

        fn user<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<Option<User>, SiteError>> {
            Box::pin(async move {
                let rows: Vec<Row> = self
                    .statement(
                        "SELECT users.id AS id, passkeys.data AS data FROM users \
                         LEFT JOIN passkeys ON passkeys.user_id = users.id WHERE users.handle = ?1",
                        &[handle.into()],
                    )?
                    .all()
                    .await
                    .and_then(|result| result.results())
                    .map_err(text)?;
                Ok(rows.first().map(|first| User {
                    id: first.id.clone(),
                    handle: handle.to_string(),
                    passkeys: rows.iter().filter_map(|row| row.data.clone()).collect(),
                }))
            })
        }

        fn create_user<'a>(
            &'a self,
            user: &'a User,
            credential_id: &'a str,
        ) -> LocalFuture<'a, Result<bool, SiteError>> {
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
        ) -> LocalFuture<'a, Result<(), SiteError>> {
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
        ) -> LocalFuture<'a, Result<(), SiteError>> {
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
        ) -> LocalFuture<'a, Result<Option<SignedIn>, SiteError>> {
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
        ) -> LocalFuture<'a, Result<Vec<Session>, SiteError>> {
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

        fn account<'a>(
            &'a self,
            user: &'a str,
        ) -> LocalFuture<'a, Result<Option<Account>, SiteError>> {
            Box::pin(async move {
                let rows: Vec<AccountRow> = self
                    .statement(
                        "SELECT id, handle, email, created_at FROM users WHERE id = ?1",
                        &[user.into()],
                    )?
                    .all()
                    .await
                    .and_then(|result| result.results())
                    .map_err(text)?;
                let Some(row) = rows.into_iter().next() else {
                    return Ok(None);
                };
                let keys: Vec<Data> = self
                    .statement(
                        "SELECT data FROM passkeys WHERE user_id = ?1 ORDER BY created_at",
                        &[user.into()],
                    )?
                    .all()
                    .await
                    .and_then(|result| result.results())
                    .map_err(text)?;
                Ok(Some(Account {
                    id: row.id,
                    handle: row.handle,
                    email: row.email,
                    created_at: row.created_at,
                    passkeys: keys.into_iter().map(|k| k.data).collect(),
                }))
            })
        }

        fn delete_user<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(async move {
                // One transaction, children first: a half-deleted account cannot be left.
                let mut steps = Vec::new();
                for sql in [
                    // An open sign-in link holds the address, so it goes too.
                    "DELETE FROM ceremonies WHERE CASE WHEN json_valid(data) \
                     THEN json_extract(data, '$.Link.email') END = \
                     (SELECT email FROM users WHERE id = ?1)",
                    "DELETE FROM sessions WHERE user_id = ?1",
                    "DELETE FROM passkeys WHERE user_id = ?1",
                    "DELETE FROM users WHERE id = ?1",
                ] {
                    steps.push(self.statement(sql, &[user.into()])?);
                }
                self.0.batch(steps).await.map(|_| ()).map_err(text)
            })
        }

        fn end_session<'a>(
            &'a self,
            user: &'a str,
            id: &'a str,
        ) -> LocalFuture<'a, Result<(), SiteError>> {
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

        fn claim<'a>(
            &'a self,
            key: &'a str,
            now: u64,
            expires_at: u64,
        ) -> LocalFuture<'a, Result<bool, SiteError>> {
            Box::pin(async move {
                let taken = self
                    .statement(
                        "INSERT INTO ceremonies (id, data, expires_at) VALUES (?1, '', ?3) \
                         ON CONFLICT (id) DO UPDATE SET expires_at = ?3 \
                         WHERE ceremonies.expires_at < ?2 RETURNING id",
                        &[
                            key.into(),
                            JsValue::from(now as f64),
                            JsValue::from(expires_at as f64),
                        ],
                    )?
                    .first::<Id>(None)
                    .await
                    .map_err(text)?;
                Ok(taken.is_some_and(|row| row.id == key))
            })
        }

        fn user_by_email<'a>(
            &'a self,
            email: &'a str,
        ) -> LocalFuture<'a, Result<Option<User>, SiteError>> {
            #[derive(Deserialize)]
            struct Found {
                id: String,
                handle: String,
            }
            Box::pin(async move {
                let found = self
                    .statement(
                        "SELECT id, handle FROM users WHERE email = ?1",
                        &[email.into()],
                    )?
                    .first::<Found>(None)
                    .await
                    .map_err(text)?;
                Ok(found.map(|f| User {
                    id: f.id,
                    handle: f.handle,
                    passkeys: Vec::new(),
                }))
            })
        }

        fn create_email_user<'a>(
            &'a self,
            user: &'a User,
            email: &'a str,
        ) -> LocalFuture<'a, Result<bool, SiteError>> {
            Box::pin(async move {
                let insert = self.statement(
                    "INSERT INTO users (id, handle, created_at, email) VALUES (?1, ?2, ?3, ?4)",
                    &[
                        user.id.as_str().into(),
                        user.handle.as_str().into(),
                        JsValue::from(now() as f64),
                        email.into(),
                    ],
                )?;
                match insert.run().await {
                    Ok(_) => Ok(true),
                    Err(error) if error.to_string().contains("UNIQUE") => Ok(false),
                    Err(error) => Err(text(error)),
                }
            })
        }

        fn add_email<'a>(
            &'a self,
            user: &'a str,
            email: &'a str,
        ) -> LocalFuture<'a, Result<bool, SiteError>> {
            Box::pin(async move {
                let update = self.statement(
                    "UPDATE users SET email = ?2 \
                     WHERE id = ?1 AND (email IS NULL OR email = ?2) RETURNING id",
                    &[user.into(), email.into()],
                )?;
                match update.first::<Id>(None).await {
                    Ok(row) => Ok(row.is_some()),
                    Err(error) if error.to_string().contains("UNIQUE") => Ok(false),
                    Err(error) => Err(text(error)),
                }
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
    use crate::server::{
        ApiMode, MemoryProfiles, MemoryPublished, Profile, ProfileStore, Profiles,
    };

    fn block<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(future)
    }

    fn post(body: serde_json::Value) -> Request {
        Request::new(body.to_string().into_bytes())
    }

    /// Passes the token `ok`.
    struct Token;

    impl Turnstile for Token {
        async fn verify(&self, token: &str, _: Option<&str>) -> Result<bool, SiteError> {
            Ok(token == "ok")
        }
    }

    fn passkeys() -> Passkeys<MemoryAccounts> {
        Passkeys::new(
            "https://example.com",
            "Test",
            MemoryAccounts::default(),
            Some(Token),
        )
        .expect("builds")
    }

    fn status(result: Result<Response, Problem>) -> u16 {
        result.map_or_else(|p| p.status.as_u16(), |r| r.status().as_u16())
    }

    #[test]
    fn a_challenge_is_answered_once() {
        let passkeys = passkeys();
        let started = block(passkeys.register_start(post(
            serde_json::json!({"handle": "Alice", "cf-turnstile-response": "ok"}),
        )))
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
            route(EXPORT, Method::Get, "/export"),
            route(DELETE_ACCOUNT, Method::Post, "/delete"),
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

    /// Something else that holds a member's data, such as profiles.
    #[derive(Clone, Default)]
    struct Notes {
        erased: Rc<RefCell<Vec<String>>>,
        broken: bool,
    }

    impl UserData for Notes {
        fn name(&self) -> &'static str {
            "notes"
        }

        fn export<'a>(
            &'a self,
            user: &'a str,
        ) -> LocalFuture<'a, Result<serde_json::Value, SiteError>> {
            Box::pin(async move { Ok(serde_json::json!([format!("note of {user}")])) })
        }

        fn erase<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(async move {
                if self.broken {
                    return Err(SiteError::backend("storage is down"));
                }
                self.erased.borrow_mut().push(user.to_string());
                Ok(())
            })
        }
    }

    fn get_body(router: &Router, path: &str, cookie: &str) -> (u16, String) {
        let request = http::Request::builder()
            .uri(format!("https://example.com{path}"))
            .header("host", "example.com")
            .header("cookie", cookie)
            .body(Vec::new())
            .expect("request");
        let response = block(router.handle(request));
        (
            response.status().as_u16(),
            String::from_utf8_lossy(response.body()).into_owned(),
        )
    }

    #[test]
    fn export_holds_everything_and_no_secret() {
        let notes = Notes::default();
        let passkeys = passkeys().holds(notes);
        let (alice, _) = sign_in(&passkeys, "alice");
        let leaked = passkeys.store.sessions.borrow()[0].0.clone();
        let router = passkeys.mount(Router::new(&SITE, ApiMode::Preview));
        assert_eq!(get_body(&router, "/export", "").0, 401);
        let (status, body) = get_body(&router, "/export", &alice);
        assert_eq!(status, 200);
        let everything: serde_json::Value = serde_json::from_str(&body).expect("json");
        assert_eq!(everything["account"]["handle"], "alice");
        assert_eq!(everything["notes"][0], "note of id-alice");
        assert!(everything["account"]["sessions"][0]["id"].is_string());
        assert!(!body.contains(&leaked), "the token hash is not exported");
    }

    #[test]
    fn deleting_removes_everything_and_only_for_the_owner() {
        let notes = Notes::default();
        let erased = notes.erased.clone();
        let passkeys = passkeys().holds(notes);
        let (alice, _) = sign_in(&passkeys, "alice");
        let (mallory, _) = sign_in(&passkeys, "mallory");
        let router = passkeys.mount(Router::new(&SITE, ApiMode::Preview));
        let delete = |cookie: &str, origin, name: &str| {
            let body = serde_json::json!({ "handle": name }).to_string();
            call(&router, "POST", "/delete", cookie, origin, &body)
        };

        assert_eq!(delete(&alice, HERE, "mallory"), 400, "not her own name");
        assert_eq!(delete(&alice, Some("https://evil.example"), "alice"), 403);
        assert_eq!(delete("", HERE, "alice"), 401);
        assert_eq!(call(&router, "GET", "/delete", &alice, None, ""), 405);
        assert!(erased.borrow().is_empty());
        assert_eq!(get_body(&router, "/me", &alice).0, 200);

        assert_eq!(delete(&alice, HERE, " Alice "), 200);
        // Again once the account is gone, for whatever was saved in between.
        assert_eq!(*erased.borrow(), ["id-alice", "id-alice"]);
        for path in ["/me", "/export"] {
            assert_eq!(get_body(&router, path, &alice).0, 401, "{path}");
        }
        assert_eq!(get_body(&router, "/me", &mallory).0, 200, "others stay");
    }

    #[test]
    fn deleting_needs_a_recent_sign_in_and_ends_every_device() {
        let passkeys = passkeys().holds(Notes::default());
        let (alice, _) = sign_in(&passkeys, "alice");
        let old = Session {
            id: "old".into(),
            label: String::new(),
            created_at: 0,
        };
        block(
            passkeys
                .store
                .create_session(&hash("old"), "id-alice", &old, u64::MAX),
        )
        .expect("stored");
        let router = passkeys.mount(Router::new(&SITE, ApiMode::Preview));
        let body = r#"{"handle":"alice"}"#;
        // The other device signed in long ago, so it cannot delete.
        let other = format!("{COOKIE}=old");
        assert_eq!(call(&router, "POST", "/delete", &other, HERE, body), 401);
        assert_eq!(get_body(&router, "/me", &alice).0, 200);
        // The fresh one can, and the old device is signed out with it.
        assert_eq!(call(&router, "POST", "/delete", &alice, HERE, body), 200);
        assert_eq!(get_body(&router, "/me", &other).0, 401);
    }

    #[test]
    fn a_failed_erase_signs_out_but_does_not_delete_the_account() {
        let notes = Notes {
            broken: true,
            ..Notes::default()
        };
        let passkeys = passkeys().holds(notes);
        let (alice, _) = sign_in(&passkeys, "alice");
        let router = passkeys.mount(Router::new(&SITE, ApiMode::Preview));
        let body = r#"{"handle":"alice"}"#;
        let failed = call(&router, "POST", "/delete", &alice, HERE, body);
        assert!(failed >= 500, "{failed}");
        // Signed out, as every device is first, but the account itself is still there to
        // sign in to and try again.
        assert_eq!(get_body(&router, "/me", &alice).0, 401);
    }

    /// An edit that was already running: it saves and publishes after the profile is erased
    /// and before the account goes. Its own clean-up fails.
    struct LateEdit {
        rows: Rc<MemoryProfiles>,
        profiles: Rc<Profiles<Rc<MemoryProfiles>, Rc<MemoryPublished>>>,
    }

    impl UserData for LateEdit {
        fn name(&self) -> &'static str {
            "late"
        }

        fn export<'a>(
            &'a self,
            _: &'a str,
        ) -> LocalFuture<'a, Result<serde_json::Value, SiteError>> {
            Box::pin(async { Ok(serde_json::Value::Null) })
        }

        fn erase<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(async move {
                let profile = Profile {
                    handle: "alice".into(),
                    bio: "late".into(),
                    updated_at: 1,
                    removed: false,
                };
                self.rows.put(user, &profile).await?;
                self.profiles.publish(&profile).await
            })
        }

        fn account_deleted<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
        ) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(async { Err(SiteError::backend("storage is down")) })
        }
    }

    #[test]
    fn an_edit_that_lands_during_the_deletion_does_not_stay_public() {
        let rows = Rc::new(MemoryProfiles::default());
        let files = Rc::new(MemoryPublished::default());
        let profiles = Rc::new(Profiles::new(
            rows.clone(),
            files.clone(),
            "https://example.com",
            "Test",
            "{{title}}",
        ));
        let late = LateEdit {
            rows: rows.clone(),
            profiles: profiles.clone(),
        };
        // The edit's holder comes second, so its `erase` runs after the profile's. That its
        // clean-up fails does not turn a finished deletion into an error.
        let passkeys = passkeys().holds(profiles.clone()).holds(late);
        let (alice, _) = sign_in(&passkeys, "alice");
        let router = passkeys.mount(Router::new(&SITE, ApiMode::Preview));
        let body = r#"{"handle":"alice"}"#;
        assert_eq!(call(&router, "POST", "/delete", &alice, HERE, body), 200);
        assert_eq!(files.keys(), Vec::<String>::new());
        assert!(block(rows.get("id-alice")).expect("get").is_none());
    }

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

    #[derive(Clone, Default)]
    struct Inbox(Rc<RefCell<Vec<Email>>>);

    impl Mailer for Inbox {
        async fn send(&self, email: &Email) -> Result<(), SiteError> {
            self.0.borrow_mut().push(email.clone());
            Ok(())
        }
    }

    impl Inbox {
        /// The part after `#` of the newest link: `{token}.{address}`.
        fn token(&self) -> String {
            let mails = self.0.borrow();
            let text = &mails.last().expect("mailed").text;
            let (_, after) = text.split_once("/sign-in#").expect("a link");
            after.split_whitespace().next().expect("token").to_string()
        }
    }

    fn with_email() -> (Passkeys<MemoryAccounts>, Inbox) {
        let inbox = Inbox::default();
        let passkeys = passkeys().email_links("hello@example.com", "/sign-in", inbox.clone());
        (passkeys, inbox)
    }

    fn ask(passkeys: &Passkeys<MemoryAccounts>, email: &str, handle: Option<&str>, cookie: &str) {
        let request = http::Request::builder()
            .header("cookie", cookie)
            .body(
                serde_json::json!({
                    "email": email,
                    "handle": handle,
                    "cf-turnstile-response": "ok",
                })
                .to_string()
                .into_bytes(),
            )
            .expect("request");
        assert_eq!(status(block(passkeys.link_start(request))), 200);
    }

    /// Posts a link's fragment as the page does: the token, and the address it shows.
    fn open(passkeys: &Passkeys<MemoryAccounts>, fragment: &str, cookie: &str) -> u16 {
        let (token, address) = fragment.split_once('.').unwrap_or((fragment, ""));
        let email = form_urlencoded::parse(format!("e={address}").as_bytes())
            .next()
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        open_as(passkeys, token, &email, cookie)
    }

    fn open_as(passkeys: &Passkeys<MemoryAccounts>, token: &str, email: &str, cookie: &str) -> u16 {
        let request = http::Request::builder()
            .header("cookie", cookie)
            .body(
                serde_json::json!({ "token": token, "email": email })
                    .to_string()
                    .into_bytes(),
            )
            .expect("request");
        status(block(passkeys.link_finish(request)))
    }

    /// Lets the next test step mail the same address again.
    fn forget_throttle(passkeys: &Passkeys<MemoryAccounts>, email: &str) {
        let key = format!("mail:{}", hash(email));
        let _ = block(passkeys.store.take_ceremony(&key, 0));
    }

    #[test]
    fn a_link_works_once_and_in_time() {
        let (passkeys, inbox) = with_email();
        ask(&passkeys, " Ann@Example.com ", Some("ann"), "");
        let token = inbox.token();
        assert!(
            inbox.0.borrow()[0]
                .text
                .contains("https://example.com/sign-in#")
        );
        assert_eq!(open(&passkeys, "guess", ""), 400);
        assert_eq!(open(&passkeys, &token, ""), 201, "the account is made");
        assert_eq!(open(&passkeys, &token, ""), 400, "used up");
        let by_passkey = post(serde_json::json!({"handle": "ann"}));
        assert_eq!(status(block(passkeys.sign_in_start(by_passkey))), 401);

        // The same address signs the same account in, whatever name is asked for.
        forget_throttle(&passkeys, "ann@example.com");
        ask(&passkeys, "ann@example.com", Some("someone-else"), "");
        assert_eq!(open(&passkeys, &inbox.token(), ""), 200);
        assert_eq!(passkeys.store.users.borrow().len(), 1);

        let link = Ceremony::Link {
            email: "ann@example.com".into(),
            handle: None,
            add_to: None,
        };
        let data = serde_json::to_string(&link).expect("json");
        let late = "late.ann%40example.com";
        block(passkeys.store.put_ceremony(&hash(late), &data, now() - 1)).expect("stored");
        assert_eq!(open(&passkeys, late, ""), 400, "expired");
    }

    #[test]
    fn a_link_signs_in_only_as_the_address_it_shows() {
        let (passkeys, inbox) = with_email();
        ask(&passkeys, "mallory+club@example.com", Some("mallory"), "");
        let fragment = inbox.token();
        assert!(
            fragment.ends_with(".mallory%2Bclub%40example.com"),
            "{fragment}"
        );
        let (token, _) = fragment.split_once('.').expect("token and address");
        // Mallory edits the link she sends Ann so the page shows Ann's address.
        assert_eq!(open_as(&passkeys, token, "ann@example.com", ""), 400);
        assert_eq!(open_as(&passkeys, token, "", ""), 400);
        assert!(passkeys.store.users.borrow().is_empty(), "no account made");
        // A wrong address does not use the link up for the person it was mailed to.
        assert_eq!(open(&passkeys, &fragment, ""), 201);

        // Nothing that could look like another address on the page is mailed.
        for lookalike in [
            "ann@ex\u{0430}mple.com",
            "ann\u{202e}@example.com",
            "a\u{200b}nn@example.com",
        ] {
            let request = post(serde_json::json!({
                "email": lookalike,
                "cf-turnstile-response": "ok",
            }));
            assert_eq!(
                status(block(passkeys.link_start(request))),
                400,
                "{lookalike}"
            );
        }
        assert_eq!(inbox.0.borrow().len(), 1);
    }

    #[test]
    fn one_address_is_mailed_once_a_minute() {
        let (passkeys, inbox) = with_email();
        ask(&passkeys, "ann@example.com", None, "");
        ask(&passkeys, "ANN@example.com", None, "");
        assert_eq!(inbox.0.borrow().len(), 1);
        // Without a name, an unknown address makes no account.
        assert_eq!(open(&passkeys, &inbox.token(), ""), 404);
    }

    #[test]
    fn creating_accounts_and_sending_mail_need_a_human() {
        let (passkeys, inbox) = with_email();
        for token in [serde_json::json!("bad"), serde_json::Value::Null] {
            let mut register = serde_json::json!({ "handle": "ann" });
            let mut link = serde_json::json!({ "email": "ann@example.com" });
            if !token.is_null() {
                register["cf-turnstile-response"] = token.clone();
                link["cf-turnstile-response"] = token.clone();
            }
            assert_eq!(status(block(passkeys.register_start(post(register)))), 403);
            assert_eq!(status(block(passkeys.link_start(post(link)))), 403);
        }
        assert!(inbox.0.borrow().is_empty());
        // Refusals don't use up the address's mail for this minute.
        ask(&passkeys, "ann@example.com", None, "");
        assert_eq!(inbox.0.borrow().len(), 1);
    }

    #[test]
    fn without_turnstile_only_the_guarded_routes_refuse() {
        let passkeys = Passkeys::new(
            "https://example.com",
            "Test",
            MemoryAccounts::default(),
            None::<Token>,
        )
        .expect("builds");
        let ask = serde_json::json!({ "handle": "ann", "cf-turnstile-response": "ok" });
        assert_eq!(status(block(passkeys.register_start(post(ask)))), 503);
        // Signing in is untouched: an unknown name is the usual refusal, not "unavailable".
        let sign_in = post(serde_json::json!({ "handle": "ann" }));
        assert_eq!(status(block(passkeys.sign_in_start(sign_in))), 401);
    }

    #[test]
    fn the_mail_limit_cannot_be_cleared() {
        let (passkeys, inbox) = with_email();
        ask(&passkeys, "ann@example.com", None, "");
        let throttle = format!("mail:{}", hash("ann@example.com"));
        assert!(block(passkeys.ceremony(&throttle)).is_err());
        ask(&passkeys, "ann@example.com", None, "");
        assert_eq!(inbox.0.borrow().len(), 1);
    }

    #[test]
    fn a_sent_link_cannot_switch_accounts() {
        let (passkeys, inbox) = with_email();
        ask(&passkeys, "mallory@example.com", Some("mallory"), "");
        assert_eq!(open(&passkeys, &inbox.token(), ""), 201);
        let (ann, _) = sign_in(&passkeys, "ann");
        forget_throttle(&passkeys, "mallory@example.com");
        ask(&passkeys, "mallory@example.com", None, "");
        assert_eq!(open(&passkeys, &inbox.token(), &ann), 409);
    }

    #[test]
    fn an_address_is_added_only_by_the_browser_that_asked() {
        let (passkeys, inbox) = with_email();
        let (mallory, _) = sign_in(&passkeys, "mallory");
        // Mallory asks for Ann's address; Ann opens the mail.
        ask(&passkeys, "ann@example.com", None, &mallory);
        assert_eq!(open(&passkeys, &inbox.token(), ""), 401);
        assert!(passkeys.store.emails.borrow().is_empty());

        let (ann, _) = sign_in(&passkeys, "ann");
        forget_throttle(&passkeys, "ann@example.com");
        ask(&passkeys, "ann@example.com", None, &ann);
        assert_eq!(open(&passkeys, &inbox.token(), &ann), 200);
        // A stolen session cannot move the account to another address.
        ask(&passkeys, "thief@example.com", None, &ann);
        assert_eq!(open(&passkeys, &inbox.token(), &ann), 409);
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

    #[test]
    fn secret_string_redacts_debug_and_compares_in_constant_time() {
        let secret = SecretString::new("top-secret-token");
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert!(!format!("{secret:?}").contains("top-secret"));
        assert!(ct_eq_str(secret.expose(), "top-secret-token"));
        assert!(!ct_eq_str(secret.expose(), "top-secret-tokeN"));
        assert!(!ct_eq_str(secret.expose(), "short"));
    }
}
