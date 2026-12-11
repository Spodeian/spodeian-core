//! Profiles (plan §15.9): a member edits a short text, D1 keeps it, and the public result is
//! published as files, `/data/u/{handle}.json` and the page `/u/{handle}`, which
//! [`Router::serve`](super::Router::serve) hands out. Deleting the account unpublishes both.
//!
//! The project declares one `Auth::Session` `POST` route with the id [`PROFILE_EDIT`] taking
//! `{"bio": "…"}`, mounts [`Profiles::mount`], serves `/u/` and `/data/` from the same
//! [`PublishStore`], and registers the profiles with
//! [`Passkeys::holds`](super::Passkeys::holds) so export and deletion include them.
//! Everything a member writes is text: the page template is filled with escaped text.
//!
//! **Stability: Experimental** · **Contexts: build | worker | native**

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use http::StatusCode;
use serde::{Deserialize, Serialize};
use web_time::{SystemTime, UNIX_EPOCH};

use super::accounts::UserData;
use super::publish::{PageFields, PublishStore, Published, fill};
use super::{LocalFuture, Problem, Request, Response, Router, SignedIn, json};

/// Route id: takes `{"bio"}` and publishes the signed-in member's profile.
pub const PROFILE_EDIT: &str = "profile-edit";

/// Route id: an `Auth::Admin` `POST` that rebuilds every published profile from the store.
pub const PROFILES_REPUBLISH: &str = "profiles-republish";

/// Profiles read per page when republishing.
const PAGE: usize = 100;

/// Longest bio, in characters.
const BIO_MAX: usize = 500;

/// A member's public profile.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// The account's name, which is also its address: `/u/{handle}`.
    pub handle: String,
    /// What the member wrote; plain text.
    pub bio: String,
    /// Unix seconds.
    pub updated_at: u64,
    /// Taken down by staff: never published, and the member cannot edit it. Not public.
    #[serde(skip)]
    pub removed: bool,
}

/// Where profile rows live.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub trait ProfileStore {
    /// The profile of account `user`.
    fn get<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Profile>, String>>;
    /// Saves it, replacing any earlier one.
    fn put<'a>(
        &'a self,
        user: &'a str,
        profile: &'a Profile,
    ) -> LocalFuture<'a, Result<(), String>>;
    /// Removes it; nothing if there is none.
    fn delete<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), String>>;
    /// The profile with this handle, and its account id.
    fn by_handle<'a>(
        &'a self,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<Option<(String, Profile)>, String>>;
    /// Whether staff took down the profile with this handle. It outlives the account.
    fn taken_down<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<bool, String>>;
    /// Marks the profile as taken down (or restores it), and records or clears the handle's
    /// takedown. Nothing if there is no profile.
    fn set_removed<'a>(
        &'a self,
        user: &'a str,
        removed: bool,
    ) -> LocalFuture<'a, Result<(), String>>;
    /// Up to `limit` profiles that are not removed, with an account id after `after`, in id
    /// order.
    fn list<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: usize,
    ) -> LocalFuture<'a, Result<Vec<(String, Profile)>, String>>;
}

impl<T: ProfileStore> ProfileStore for Rc<T> {
    fn get<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Profile>, String>> {
        (**self).get(user)
    }

    fn put<'a>(
        &'a self,
        user: &'a str,
        profile: &'a Profile,
    ) -> LocalFuture<'a, Result<(), String>> {
        (**self).put(user, profile)
    }

    fn delete<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), String>> {
        (**self).delete(user)
    }

    fn by_handle<'a>(
        &'a self,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<Option<(String, Profile)>, String>> {
        (**self).by_handle(handle)
    }

    fn taken_down<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<bool, String>> {
        (**self).taken_down(handle)
    }

    fn set_removed<'a>(
        &'a self,
        user: &'a str,
        removed: bool,
    ) -> LocalFuture<'a, Result<(), String>> {
        (**self).set_removed(user, removed)
    }

    fn list<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: usize,
    ) -> LocalFuture<'a, Result<Vec<(String, Profile)>, String>> {
        (**self).list(after, limit)
    }
}

/// Profile rows in memory.
///
/// **Stability: Experimental** · **Contexts: build | native**
#[derive(Debug, Default)]
pub struct MemoryProfiles(
    RefCell<HashMap<String, Profile>>,
    RefCell<std::collections::HashSet<String>>,
);

impl ProfileStore for MemoryProfiles {
    fn get<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Profile>, String>> {
        Box::pin(async move { Ok(self.0.borrow().get(user).cloned()) })
    }

    fn put<'a>(
        &'a self,
        user: &'a str,
        profile: &'a Profile,
    ) -> LocalFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let mut all = self.0.borrow_mut();
            let removed = all.get(user).is_some_and(|p| p.removed);
            all.insert(
                user.to_string(),
                Profile {
                    removed,
                    ..profile.clone()
                },
            );
            Ok(())
        })
    }

    fn delete<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.0.borrow_mut().remove(user);
            Ok(())
        })
    }

    fn by_handle<'a>(
        &'a self,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<Option<(String, Profile)>, String>> {
        Box::pin(async move {
            Ok(self
                .0
                .borrow()
                .iter()
                .find(|(_, p)| p.handle == handle)
                .map(|(id, p)| (id.clone(), p.clone())))
        })
    }

    fn taken_down<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<bool, String>> {
        Box::pin(async move { Ok(self.1.borrow().contains(handle)) })
    }

    fn set_removed<'a>(
        &'a self,
        user: &'a str,
        removed: bool,
    ) -> LocalFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if let Some(profile) = self.0.borrow_mut().get_mut(user) {
                profile.removed = removed;
                if removed {
                    self.1.borrow_mut().insert(profile.handle.clone());
                } else {
                    self.1.borrow_mut().remove(&profile.handle);
                }
            }
            Ok(())
        })
    }

    fn list<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: usize,
    ) -> LocalFuture<'a, Result<Vec<(String, Profile)>, String>> {
        Box::pin(async move {
            let mut all: Vec<_> = self
                .0
                .borrow()
                .iter()
                .filter(|(id, p)| !p.removed && after.is_none_or(|a| id.as_str() > a))
                .map(|(id, p)| (id.clone(), p.clone()))
                .collect();
            all.sort_by(|a, b| a.0.cmp(&b.0));
            all.truncate(limit);
            Ok(all)
        })
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn storage(error: String) -> Problem {
    Problem::new(StatusCode::SERVICE_UNAVAILABLE, error)
}

#[derive(Deserialize)]
struct Edit {
    bio: String,
}

/// Plain text, trimmed, within the limit, with no control characters but newlines.
fn clean_bio(raw: &str) -> Result<String, Problem> {
    let bio = raw.trim().replace("\r\n", "\n");
    if bio.chars().count() > BIO_MAX || bio.chars().any(|c| c.is_control() && c != '\n') {
        return Err(Problem::new(
            StatusCode::BAD_REQUEST,
            format!("The bio must be plain text of at most {BIO_MAX} characters."),
        ));
    }
    Ok(bio)
}

/// Profile editing and publishing over a store.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub struct Profiles<S, P> {
    store: S,
    published: P,
    origin: String,
    site_name: String,
    template: &'static str,
}

impl<S: ProfileStore + 'static, P: PublishStore + 'static> Profiles<S, P> {
    /// Profiles for pages served from `origin` (such as `https://example.com`). `template` is
    /// the build's page template with `{{title}}`, `{{description}}`, `{{canonical}}` and
    /// `{{noscript}}` where each belongs (see [`fill`]).
    #[must_use]
    pub fn new(
        store: S,
        published: P,
        origin: &str,
        site_name: &str,
        template: &'static str,
    ) -> Self {
        Self {
            store,
            published,
            origin: origin.trim_end_matches('/').to_string(),
            site_name: site_name.to_string(),
            template,
        }
    }

    fn page_key(handle: &str) -> String {
        format!("/u/{handle}")
    }

    fn data_key(handle: &str) -> String {
        format!("/data/u/{handle}.json")
    }

    /// Writes the profile's JSON and page. Safe to repeat: it replaces what is there.
    ///
    /// # Errors
    /// When the store refuses.
    pub async fn publish(&self, profile: &Profile) -> Result<(), String> {
        let handle = &profile.handle;
        let description = if profile.bio.is_empty() {
            format!("{handle} on {}", self.site_name)
        } else {
            profile.bio.chars().take(160).collect()
        };
        let title = format!("{handle} · {}", self.site_name);
        let canonical = format!("{}{}", self.origin, Self::page_key(handle));
        let page = fill(
            self.template,
            &PageFields {
                title: &title,
                description: &description,
                canonical: &canonical,
                noscript: &profile.bio,
            },
        );
        let data = serde_json::to_vec(profile).map_err(|e| e.to_string())?;
        // The data first: a page that exists always has its data.
        self.published
            .put(
                &Self::data_key(handle),
                Published {
                    body: data,
                    content_type: "application/json".into(),
                },
            )
            .await?;
        self.published
            .put(
                &Self::page_key(handle),
                Published {
                    body: page.into_bytes(),
                    content_type: "text/html; charset=utf-8".into(),
                },
            )
            .await
    }

    /// Removes the profile's published files.
    ///
    /// # Errors
    /// When the store refuses.
    pub async fn unpublish(&self, handle: &str) -> Result<(), String> {
        self.published.delete(&Self::page_key(handle)).await?;
        self.published.delete(&Self::data_key(handle)).await
    }

    /// Whether a profile with this handle exists.
    pub(super) async fn exists(&self, handle: &str) -> Result<bool, String> {
        Ok(self.store.by_handle(handle).await?.is_some())
    }

    /// Takes the profile with this handle down: marks it removed and deletes its files.
    /// Returns whether there was one. Safe to repeat.
    ///
    /// # Errors
    /// When the store refuses.
    pub async fn take_down(&self, handle: &str) -> Result<bool, String> {
        let Some((user, _)) = self.store.by_handle(handle).await? else {
            return Ok(false);
        };
        // Marked first, so a failure in between never leaves a profile that can be republished.
        self.store.set_removed(&user, true).await?;
        self.unpublish(handle).await?;
        Ok(true)
    }

    /// Publishes every stored profile again; the files come out the same as when each was
    /// first published. Returns how many. Safe to repeat, and a failure part-way leaves what
    /// was done in place, so run it again.
    ///
    /// # Errors
    /// When the store refuses.
    pub async fn republish_all(&self) -> Result<usize, String> {
        let mut count = 0;
        let mut after: Option<String> = None;
        loop {
            let page = self.store.list(after.as_deref(), PAGE).await?;
            let Some(last) = page.last() else {
                return Ok(count);
            };
            after = Some(last.0.clone());
            for (_, profile) in &page {
                self.publish(profile).await?;
                count += 1;
            }
        }
    }

    async fn edit(&self, request: Request) -> Result<Response, Problem> {
        let me = request
            .extensions()
            .get::<SignedIn>()
            .ok_or_else(|| Problem::new(StatusCode::UNAUTHORIZED, "Sign in first."))?;
        let edit: Edit = serde_json::from_slice(request.body())
            .map_err(|_| Problem::new(StatusCode::BAD_REQUEST, "The request is not understood."))?;
        let taken = || {
            Problem::new(
                StatusCode::FORBIDDEN,
                "This profile was taken down by a moderator.",
            )
        };
        if self.store.taken_down(&me.handle).await.map_err(storage)? {
            return Err(taken());
        }
        let profile = Profile {
            handle: me.handle.clone(),
            bio: clean_bio(&edit.bio)?,
            updated_at: now(),
            removed: false,
        };
        self.store.put(&me.user, &profile).await.map_err(storage)?;
        // If publishing fails the row is saved and the member's next edit heals it.
        // shortcut: no bulk republish yet; add one when a template change must reach every page.
        self.publish(&profile).await.map_err(storage)?;
        // An account deleted, or a profile taken down, while this edit ran must not leave
        // files behind.
        if self.store.get(&me.user).await.map_err(storage)?.is_none() {
            self.unpublish(&profile.handle).await.map_err(storage)?;
            return Err(Problem::new(StatusCode::UNAUTHORIZED, "Sign in first."));
        }
        if self
            .store
            .taken_down(&profile.handle)
            .await
            .map_err(storage)?
        {
            self.unpublish(&profile.handle).await.map_err(storage)?;
            return Err(taken());
        }
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({
                "published": [Self::page_key(&profile.handle), Self::data_key(&profile.handle)],
            }),
        ))
    }

    /// Sets the handler of [`PROFILE_EDIT`]. Returns the profiles too, to register with
    /// [`Passkeys::holds`](super::Passkeys::holds).
    pub fn mount(self, router: Router) -> (Router, Rc<Self>) {
        let this = Rc::new(self);
        let handler = this.clone();
        let router = router.on(PROFILE_EDIT, move |request| {
            let this = handler.clone();
            async move { this.edit(request).await }
        });
        let again = this.clone();
        let router = router.on(PROFILES_REPUBLISH, move |_| {
            let this = again.clone();
            async move {
                let count = this.republish_all().await.map_err(storage)?;
                Ok(json(
                    StatusCode::OK,
                    &serde_json::json!({ "republished": count }),
                ))
            }
        });
        (router, this)
    }
}

impl<S: ProfileStore + 'static, P: PublishStore + 'static> UserData for Rc<Profiles<S, P>> {
    fn name(&self) -> &'static str {
        "profile"
    }

    fn export<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<serde_json::Value, String>> {
        Box::pin(async move {
            let Some(profile) = self.store.get(user).await? else {
                return Ok(serde_json::Value::Null);
            };
            let mut value = serde_json::to_value(&profile).map_err(|e| e.to_string())?;
            // The public file leaves this out; the member is told.
            value["taken_down"] = profile.removed.into();
            Ok(value)
        })
    }

    fn erase<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), String>> {
        Box::pin(async move {
            // The files first, while the row still says whose they are: a retry can finish.
            if let Some(profile) = self.store.get(user).await? {
                self.unpublish(&profile.handle).await?;
            }
            self.store.delete(user).await
        })
    }
}

#[cfg(target_arch = "wasm32")]
pub use d1::D1Profiles;

#[cfg(target_arch = "wasm32")]
mod d1 {
    use serde::Deserialize;
    use worker::{D1Database, wasm_bindgen::JsValue};

    use super::{LocalFuture, Profile, ProfileStore};

    /// Profile rows in D1, with the table of [`super::super::ACCOUNTS_SCHEMA`].
    ///
    /// **Stability: Experimental** · **Contexts: worker**
    pub struct D1Profiles(pub D1Database);

    #[derive(Deserialize)]
    struct Row {
        handle: String,
        bio: String,
        updated_at: u64,
        removed: i64,
    }

    impl Row {
        fn profile(self) -> Profile {
            Profile {
                handle: self.handle,
                bio: self.bio,
                updated_at: self.updated_at,
                removed: self.removed != 0,
            }
        }
    }

    fn text(error: worker::Error) -> String {
        worker::console_error!("profiles: {error}");
        error.to_string()
    }

    impl ProfileStore for D1Profiles {
        fn get<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Profile>, String>> {
            Box::pin(async move {
                let rows: Vec<Row> = self
                    .0
                    .prepare(
                        "SELECT handle, bio, updated_at, removed FROM profiles WHERE user_id = ?1",
                    )
                    .bind(&[user.into()])
                    .map_err(text)?
                    .all()
                    .await
                    .and_then(|result| result.results())
                    .map_err(text)?;
                Ok(rows.into_iter().next().map(|r| r.profile()))
            })
        }

        fn put<'a>(
            &'a self,
            user: &'a str,
            profile: &'a Profile,
        ) -> LocalFuture<'a, Result<(), String>> {
            Box::pin(async move {
                self.0
                    .prepare(
                        "INSERT INTO profiles (user_id, handle, bio, updated_at) \
                         VALUES (?1, ?2, ?3, ?4) ON CONFLICT (user_id) DO UPDATE SET \
                         handle = excluded.handle, bio = excluded.bio, updated_at = excluded.updated_at",
                    )
                    .bind(&[
                        user.into(),
                        profile.handle.as_str().into(),
                        profile.bio.as_str().into(),
                        JsValue::from(profile.updated_at as f64),
                    ])
                    .map_err(text)?
                    .run()
                    .await
                    .map(|_| ())
                    .map_err(text)
            })
        }

        fn by_handle<'a>(
            &'a self,
            handle: &'a str,
        ) -> LocalFuture<'a, Result<Option<(String, Profile)>, String>> {
            #[derive(Deserialize)]
            struct Found {
                user_id: String,
                #[serde(flatten)]
                row: Row,
            }
            Box::pin(async move {
                let rows: Vec<Found> = self
                    .0
                    .prepare(
                        "SELECT user_id, handle, bio, updated_at, removed FROM profiles \
                         WHERE handle = ?1",
                    )
                    .bind(&[handle.into()])
                    .map_err(text)?
                    .all()
                    .await
                    .and_then(|result| result.results())
                    .map_err(text)?;
                Ok(rows
                    .into_iter()
                    .next()
                    .map(|r| (r.user_id, r.row.profile())))
            })
        }

        fn taken_down<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<bool, String>> {
            #[derive(Deserialize)]
            struct Count {
                n: u64,
            }
            Box::pin(async move {
                let rows: Vec<Count> = self
                    .0
                    .prepare("SELECT COUNT(*) AS n FROM takedowns WHERE handle = ?1")
                    .bind(&[handle.into()])
                    .map_err(text)?
                    .all()
                    .await
                    .and_then(|result| result.results())
                    .map_err(text)?;
                Ok(rows.first().is_some_and(|c| c.n > 0))
            })
        }

        fn set_removed<'a>(
            &'a self,
            user: &'a str,
            removed: bool,
        ) -> LocalFuture<'a, Result<(), String>> {
            Box::pin(async move {
                // The takedown first: if the flag then fails, the handle is still barred.
                let tombstone = if removed {
                    "INSERT OR IGNORE INTO takedowns (handle) SELECT handle FROM profiles WHERE user_id = ?1"
                } else {
                    "DELETE FROM takedowns WHERE handle IN (SELECT handle FROM profiles WHERE user_id = ?1)"
                };
                self.0
                    .prepare(tombstone)
                    .bind(&[user.into()])
                    .map_err(text)?
                    .run()
                    .await
                    .map_err(text)?;
                self.0
                    .prepare("UPDATE profiles SET removed = ?2 WHERE user_id = ?1")
                    .bind(&[user.into(), JsValue::from(f64::from(u8::from(removed)))])
                    .map_err(text)?
                    .run()
                    .await
                    .map(|_| ())
                    .map_err(text)
            })
        }

        fn list<'a>(
            &'a self,
            after: Option<&'a str>,
            limit: usize,
        ) -> LocalFuture<'a, Result<Vec<(String, Profile)>, String>> {
            #[derive(Deserialize)]
            struct Listed {
                user_id: String,
                #[serde(flatten)]
                row: Row,
            }
            Box::pin(async move {
                let rows: Vec<Listed> = self
                    .0
                    .prepare(
                        "SELECT user_id, handle, bio, updated_at, removed FROM profiles \
                         WHERE removed = 0 AND user_id > ?1 ORDER BY user_id LIMIT ?2",
                    )
                    .bind(&[after.unwrap_or("").into(), JsValue::from(limit as f64)])
                    .map_err(text)?
                    .all()
                    .await
                    .and_then(|result| result.results())
                    .map_err(text)?;
                Ok(rows
                    .into_iter()
                    .map(|r| (r.user_id, r.row.profile()))
                    .collect())
            })
        }

        fn delete<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), String>> {
            Box::pin(async move {
                self.0
                    .prepare("DELETE FROM profiles WHERE user_id = ?1")
                    .bind(&[user.into()])
                    .map_err(text)?
                    .run()
                    .await
                    .map(|_| ())
                    .map_err(text)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{ApiRoute, Auth, Limit, Method, SiteManifest, Trust};
    use crate::server::{ApiMode, MemoryPublished, Sessions};

    const TEMPLATE: &str = "<title>{{title}}</title><meta name=description content=\"{{description}}\">\
                            <link rel=canonical href=\"{{canonical}}\"><noscript>{{noscript}}</noscript>";

    static SITE: SiteManifest = SiteManifest {
        api: &[ApiRoute {
            id: PROFILE_EDIT,
            method: Method::Post,
            path: "/profile",
            why: &[Trust::Private],
            auth: Auth::Session,
            effects: &[],
            limit: Limit::per_minute(60),
        }],
        ..SiteManifest::DEFAULTS
    };

    /// `cookie: u=<handle>` is signed in as that handle.
    struct Cookie;

    impl Sessions for Cookie {
        fn signed_in<'a>(
            &'a self,
            request: &'a Request,
        ) -> LocalFuture<'a, Result<Option<SignedIn>, Problem>> {
            Box::pin(async move {
                Ok(request
                    .headers()
                    .get("cookie")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.strip_prefix("u="))
                    .map(|handle| SignedIn {
                        user: format!("id-{handle}"),
                        handle: handle.to_string(),
                        session: "s".into(),
                    }))
            })
        }
    }

    fn block<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(future)
    }

    struct Setup {
        router: Router,
        files: Rc<MemoryPublished>,
        profiles: Rc<Profiles<Rc<MemoryProfiles>, Rc<MemoryPublished>>>,
        rows: Rc<MemoryProfiles>,
    }

    fn setup() -> Setup {
        let files = Rc::new(MemoryPublished::default());
        let rows = Rc::new(MemoryProfiles::default());
        let profiles = Profiles::new(
            rows.clone(),
            files.clone(),
            "https://club.test/",
            "Club",
            TEMPLATE,
        );
        let router = Router::new(&SITE, ApiMode::Preview)
            .sessions(Cookie)
            .serve("/u/", files.clone())
            .serve("/data/", files.clone());
        let (router, profiles) = profiles.mount(router);
        Setup {
            router,
            files,
            profiles,
            rows,
        }
    }

    fn send(
        router: &Router,
        method: &str,
        path: &str,
        cookie: &str,
        origin: Option<&str>,
        body: &str,
    ) -> (u16, Vec<u8>, http::HeaderMap) {
        let mut request = http::Request::builder()
            .method(method)
            .uri(format!("https://club.test{path}"))
            .header("host", "club.test");
        if !cookie.is_empty() {
            request = request.header("cookie", cookie);
        }
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        let response =
            block(router.handle(request.body(body.as_bytes().to_vec()).expect("request")));
        (
            response.status().as_u16(),
            response.body().clone(),
            response.headers().clone(),
        )
    }

    const HERE: Option<&str> = Some("https://club.test");

    fn edit(setup: &Setup, who: &str, bio: &str) -> u16 {
        let body = serde_json::json!({ "bio": bio }).to_string();
        send(&setup.router, "POST", "/profile", who, HERE, &body).0
    }

    #[test]
    fn an_edit_publishes_a_page_and_its_data_with_everything_escaped() {
        let s = setup();
        assert_eq!(
            edit(&s, "u=alice", "Hi <script>alert(1)</script> & \"you\""),
            200
        );
        let (status, body, headers) = send(&s.router, "GET", "/u/alice", "", None, "");
        let page = String::from_utf8(body).expect("utf8");
        assert_eq!(status, 200);
        assert_eq!(headers["content-type"], "text/html; charset=utf-8");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert!(page.contains("<title>alice · Club</title>"), "{page}");
        assert!(
            page.contains("href=\"https://club.test/u/alice\""),
            "{page}"
        );
        assert!(!page.contains("<script>"), "{page}");
        assert!(page.contains("&lt;script&gt;"), "{page}");
        let (status, body, headers) = send(&s.router, "GET", "/data/u/alice.json", "", None, "");
        assert_eq!(status, 200);
        assert_eq!(headers["content-type"], "application/json");
        let data: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(data["handle"], "alice");
        assert!(
            data["bio"].as_str().expect("bio").contains("<script>"),
            "data is data"
        );
        // A second edit replaces; HEAD has no body.
        assert_eq!(edit(&s, "u=alice", "Second"), 200);
        let (_, body, _) = send(&s.router, "GET", "/data/u/alice.json", "", None, "");
        assert!(String::from_utf8_lossy(&body).contains("Second"));
        assert_eq!(
            send(&s.router, "HEAD", "/u/alice", "", None, "").1,
            Vec::<u8>::new()
        );
    }

    #[test]
    fn only_a_signed_in_member_edits_only_their_own_and_within_limits() {
        let s = setup();
        assert_eq!(edit(&s, "", "x"), 401);
        let body = r#"{"bio":"x"}"#;
        assert_eq!(
            send(
                &s.router,
                "POST",
                "/profile",
                "u=alice",
                Some("https://evil.test"),
                body
            )
            .0,
            403
        );
        assert_eq!(edit(&s, "u=alice", &"a".repeat(501)), 400);
        assert_eq!(edit(&s, "u=alice", "bad\u{7}"), 400);
        assert_eq!(
            send(&s.router, "POST", "/profile", "u=alice", HERE, "nope").0,
            400
        );
        assert!(
            s.files.keys().is_empty(),
            "nothing published for refused edits"
        );
        // Bob's edit lands on bob's page, never alice's.
        assert_eq!(edit(&s, "u=bob", "bob here"), 200);
        assert_eq!(s.files.keys(), ["/data/u/bob.json", "/u/bob"]);
    }

    #[test]
    #[should_panic(expected = "lies under the served prefix")]
    fn a_served_prefix_may_not_cover_an_api_route() {
        let _ = Router::new(&SITE, ApiMode::Preview).serve("/pro", MemoryPublished::default());
    }

    #[test]
    fn serving_answers_only_for_what_is_published_by_plain_paths() {
        let s = setup();
        edit(&s, "u=alice", "x");
        for (path, want) in [
            ("/u/nobody", 404),
            ("/u/../data/u/alice.json", 404),
            ("/u//alice", 404),
            ("/u/alice/", 404),
            ("/u/%2e%2e/x", 404),
        ] {
            assert_eq!(send(&s.router, "GET", path, "", None, "").0, want, "{path}");
        }
        assert_eq!(send(&s.router, "POST", "/u/alice", "", HERE, "").0, 405);
    }

    #[test]
    fn republishing_rebuilds_every_file_exactly_and_heals_a_partial_failure() {
        let s = setup();
        for who in ["alice", "bob", "carol"] {
            edit(&s, &format!("u={who}"), &format!("about {who} <b>"));
        }
        let snapshot = |s: &Setup| -> Vec<(String, Vec<u8>)> {
            s.files
                .keys()
                .into_iter()
                .map(|k| {
                    let body = block(s.files.get(&k)).expect("get").expect("there").body;
                    (k, body)
                })
                .collect()
        };
        let before = snapshot(&s);
        assert_eq!(before.len(), 6);
        // Lose everything, and one page changed behind our back.
        for (key, _) in &before {
            block(s.files.delete(key)).expect("delete");
        }
        assert_eq!(block(s.profiles.republish_all()).expect("republish"), 3);
        assert_eq!(snapshot(&s), before, "identical files");
        // Again is harmless; a profile that has been erased is not brought back.
        block(s.profiles.erase("id-bob")).expect("erase");
        assert_eq!(block(s.profiles.republish_all()).expect("republish"), 2);
        assert_eq!(s.files.keys().len(), 4);
        assert_eq!(send(&s.router, "GET", "/u/bob", "", None, "").0, 404);
    }

    #[test]
    fn deleting_the_account_unpublishes_and_a_failed_erase_can_be_retried() {
        let s = setup();
        edit(&s, "u=alice", "bye");
        edit(&s, "u=bob", "stay");
        let alice = "id-alice";
        assert_eq!(
            block(s.profiles.export(alice)).expect("export")["bio"],
            "bye"
        );
        s.files.fail_next_delete();
        assert!(block(s.profiles.erase(alice)).is_err());
        assert!(
            block(s.rows.get(alice)).expect("get").is_some(),
            "the row is kept for the retry"
        );
        block(s.profiles.erase(alice)).expect("erased");
        block(s.profiles.erase(alice)).expect("and again");
        assert_eq!(s.files.keys(), ["/data/u/bob.json", "/u/bob"]);
        assert_eq!(send(&s.router, "GET", "/u/alice", "", None, "").0, 404);
        assert!(block(s.rows.get(alice)).expect("get").is_none());
        assert_eq!(
            block(s.profiles.export(alice)).expect("export"),
            serde_json::Value::Null
        );
    }
}
