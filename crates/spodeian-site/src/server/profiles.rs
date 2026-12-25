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

use crate::SiteError;
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
};

use http::StatusCode;
use serde::{Deserialize, Serialize};
use web_time::{SystemTime, UNIX_EPOCH};

use super::accounts::{UserData, valid_handle};
use super::publish::{PageFields, PublishStore, Published, fill};
use super::{LocalFuture, Problem, Request, Response, Router, SignedIn, json};

/// Route id: takes `{"bio"}` and publishes the signed-in member's profile.
pub const PROFILE_EDIT: &str = "profile-edit";

/// Route id: an `Auth::Admin` `POST` that rebuilds published profiles from the store. With
/// `{"after": null}`, or the last answer's `next` as `after`, it does one
/// [`Profiles::republish_batch`] and answers `{"republished": n, "next": …}`, `next` being
/// `null` when nothing is left. With no body it does them all, which only a small site can
/// finish within one request.
pub const PROFILES_REPUBLISH: &str = "profiles-republish";

/// Profiles in one republish batch. Each takes four store calls, five hundred at most with
/// the clean-up's, which leaves room under the thousand a free Worker may make per request.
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

/// What one [`Profiles::republish_batch`] did.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Republished {
    /// Profiles published by this batch.
    pub published: usize,
    /// Where the next batch starts; `None` when nothing is left.
    pub next: Option<String>,
}

/// Where a republish has got to: the rows first, then the files left without one.
enum Cursor<'a> {
    /// Rows after this account id.
    Rows(Option<&'a str>),
    /// Files of handles after this one.
    Files(&'a str),
}

impl<'a> Cursor<'a> {
    fn parse(after: Option<&'a str>) -> Option<Self> {
        let Some(after) = after else {
            return Some(Self::Rows(None));
        };
        match after.split_once(':')? {
            ("rows", id) => Some(Self::Rows(Some(id))),
            ("files", handle) => Some(Self::Files(handle)),
            _ => None,
        }
    }
}

/// Where profile rows live.
///
/// A profile read from here is `removed` if its row is marked or its handle has a takedown.
/// The two are written apart, and the takedown alone is enough to keep it from the public.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub trait ProfileStore {
    /// The profile of account `user`.
    fn get<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Profile>, SiteError>>;
    /// Saves it, replacing any earlier one. A store that keeps accounts too must refuse it
    /// once the account is gone, as D1's foreign key does.
    fn put<'a>(
        &'a self,
        user: &'a str,
        profile: &'a Profile,
    ) -> LocalFuture<'a, Result<(), SiteError>>;
    /// Removes it; nothing if there is none.
    fn delete<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>>;
    /// The profile with this handle, and its account id.
    fn by_handle<'a>(
        &'a self,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<Option<(String, Profile)>, SiteError>>;
    /// Whether staff took down the profile with this handle. It outlives the account.
    fn taken_down<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<bool, SiteError>>;
    /// Marks the profile as taken down (or restores it), and records or clears the handle's
    /// takedown. Nothing if there is no profile.
    fn set_removed<'a>(
        &'a self,
        user: &'a str,
        removed: bool,
    ) -> LocalFuture<'a, Result<(), SiteError>>;
    /// Up to `limit` profiles that are not removed, with an account id after `after`, in id
    /// order.
    fn list<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: usize,
    ) -> LocalFuture<'a, Result<Vec<(String, Profile)>, SiteError>>;
}

impl<T: ProfileStore> ProfileStore for Rc<T> {
    fn get<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Profile>, SiteError>> {
        (**self).get(user)
    }

    fn put<'a>(
        &'a self,
        user: &'a str,
        profile: &'a Profile,
    ) -> LocalFuture<'a, Result<(), SiteError>> {
        (**self).put(user, profile)
    }

    fn delete<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
        (**self).delete(user)
    }

    fn by_handle<'a>(
        &'a self,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<Option<(String, Profile)>, SiteError>> {
        (**self).by_handle(handle)
    }

    fn taken_down<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<bool, SiteError>> {
        (**self).taken_down(handle)
    }

    fn set_removed<'a>(
        &'a self,
        user: &'a str,
        removed: bool,
    ) -> LocalFuture<'a, Result<(), SiteError>> {
        (**self).set_removed(user, removed)
    }

    fn list<'a>(
        &'a self,
        after: Option<&'a str>,
        limit: usize,
    ) -> LocalFuture<'a, Result<Vec<(String, Profile)>, SiteError>> {
        (**self).list(after, limit)
    }
}

/// Profile rows in memory.
///
/// **Stability: Experimental** · **Contexts: build | native**
#[derive(Debug, Default)]
pub struct MemoryProfiles(RefCell<HashMap<String, Profile>>, RefCell<HashSet<String>>);

impl MemoryProfiles {
    fn read(&self, row: &Profile) -> Profile {
        Profile {
            removed: row.removed || self.1.borrow().contains(&row.handle),
            ..row.clone()
        }
    }
}

impl ProfileStore for MemoryProfiles {
    fn get<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Profile>, SiteError>> {
        Box::pin(async move { Ok(self.0.borrow().get(user).map(|p| self.read(p))) })
    }

    fn put<'a>(
        &'a self,
        user: &'a str,
        profile: &'a Profile,
    ) -> LocalFuture<'a, Result<(), SiteError>> {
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

    fn delete<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            self.0.borrow_mut().remove(user);
            Ok(())
        })
    }

    fn by_handle<'a>(
        &'a self,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<Option<(String, Profile)>, SiteError>> {
        Box::pin(async move {
            Ok(self
                .0
                .borrow()
                .iter()
                .find(|(_, p)| p.handle == handle)
                .map(|(id, p)| (id.clone(), self.read(p))))
        })
    }

    fn taken_down<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<bool, SiteError>> {
        Box::pin(async move { Ok(self.1.borrow().contains(handle)) })
    }

    fn set_removed<'a>(
        &'a self,
        user: &'a str,
        removed: bool,
    ) -> LocalFuture<'a, Result<(), SiteError>> {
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
    ) -> LocalFuture<'a, Result<Vec<(String, Profile)>, SiteError>> {
        Box::pin(async move {
            let mut all: Vec<_> = self
                .0
                .borrow()
                .iter()
                .filter(|(id, _)| after.is_none_or(|a| id.as_str() > a))
                .map(|(id, p)| (id.clone(), self.read(p)))
                .filter(|(_, p)| !p.removed)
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

/// The store's own message is logged, never shown to the visitor.
fn storage(why: SiteError) -> Problem {
    super::log_failure("profiles", &why);
    Problem::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "Profiles are not available right now.",
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    bio: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    after: Option<String>,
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
    pub async fn publish(&self, profile: &Profile) -> Result<(), SiteError> {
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
        let data = serde_json::to_vec(profile).map_err(SiteError::backend)?;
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
    pub async fn unpublish(&self, handle: &str) -> Result<(), SiteError> {
        self.published.delete(&Self::page_key(handle)).await?;
        self.published.delete(&Self::data_key(handle)).await
    }

    /// The handle whose file `key` is, if it is a profile's file.
    fn handle_of(key: &str) -> Option<&str> {
        let handle = key.strip_prefix("/u/").or_else(|| {
            key.strip_prefix("/data/u/")
                .and_then(|name| name.strip_suffix(".json"))
        })?;
        valid_handle(handle)
            .is_ok_and(|valid| valid == handle)
            .then_some(handle)
    }

    /// The profile that should be public at `handle` now, with its account id.
    async fn live(&self, handle: &str) -> Result<Option<(String, Profile)>, SiteError> {
        let found = self.store.by_handle(handle).await?;
        Ok(found.filter(|(_, profile)| !profile.removed))
    }

    /// Makes the files at `handle` match the stored profile, or removes them if there is none
    /// or it was taken down. Returns the profile that is public now, with its account id.
    ///
    /// Whatever changes a row calls this afterwards, and it looks at the row again after
    /// writing. So of several requests that overlap, the last to write sees the last change,
    /// and a file never outlives its account or replaces the files of a handle's new owner.
    /// It goes round again only when the row really changed, so it ends.
    async fn settle(&self, handle: &str) -> Result<Option<(String, Profile)>, SiteError> {
        let mut live = self.live(handle).await?;
        loop {
            let written = match &live {
                Some((_, profile)) => self.publish(profile).await,
                None => self.unpublish(handle).await,
            };
            // Looked at even after a failed write, which may have left one of the two files.
            let now = self.live(handle).await?;
            if now == live {
                return written.map(|()| live);
            }
            live = now;
        }
    }

    /// Whether a profile with this handle exists.
    pub(super) async fn exists(&self, handle: &str) -> Result<bool, SiteError> {
        Ok(self.store.by_handle(handle).await?.is_some())
    }

    /// Takes the profile with this handle down: marks it removed and deletes its files.
    /// Returns whether there was one. Files left at the handle without a profile are removed
    /// all the same. Safe to repeat.
    ///
    /// # Errors
    /// When the store refuses.
    pub async fn take_down(&self, handle: &str) -> Result<bool, SiteError> {
        let Some((user, _)) = self.store.by_handle(handle).await? else {
            // Only a handle as published names files to remove.
            if valid_handle(handle).is_ok_and(|valid| valid == handle) {
                self.settle(handle).await?;
            }
            return Ok(false);
        };
        // Marked first, so a failure in between never leaves a profile that can be republished.
        self.store.set_removed(&user, true).await?;
        self.settle(handle).await?;
        Ok(true)
    }

    /// Publishes every stored profile again; the files come out the same as when each was
    /// first published. An account deleted or a profile taken down meanwhile stays
    /// unpublished. Files at `/u/{handle}` and `/data/u/{handle}.json` with no public profile
    /// are removed: an earlier clean-up that failed may have left them. Returns how many
    /// profiles were published. Safe to repeat, and a failure part-way leaves what was done in
    /// place, so run it again.
    ///
    /// A Worker limits the store calls of one request, so a route uses
    /// [`Self::republish_batch`] instead.
    ///
    /// # Errors
    /// When the store refuses.
    pub async fn republish_all(&self) -> Result<usize, SiteError> {
        let mut count = 0;
        let mut after: Option<String> = None;
        loop {
            let batch = self.republish_batch(after.as_deref()).await?;
            count += batch.published;
            if batch.next.is_none() {
                return Ok(count);
            }
            after = batch.next;
        }
    }

    /// One bounded step of [`Self::republish_all`]: pass `None` to start, then each answer's
    /// [`Republished::next`] until there is none. Profiles are published first, a hundred to a
    /// batch, then leftover files are removed. Safe to repeat: after a failure, pass the same
    /// cursor again.
    ///
    /// ```no_run
    /// # use spodeian_site::{SiteError, server::{ProfileStore, Profiles, PublishStore}};
    /// async fn run<S: ProfileStore + 'static, P: PublishStore + 'static>(
    ///     profiles: &Profiles<S, P>,
    /// ) -> Result<(), SiteError> {
    ///     let mut after = None;
    ///     loop {
    ///         after = profiles.republish_batch(after.as_deref()).await?.next;
    ///         if after.is_none() {
    ///             return Ok(());
    ///         }
    ///     }
    /// }
    /// ```
    ///
    /// # Errors
    /// When the store refuses, or `after` is not a cursor this returned.
    pub async fn republish_batch(&self, after: Option<&str>) -> Result<Republished, SiteError> {
        let cursor = Cursor::parse(after)
            .ok_or_else(|| SiteError::Config("unknown republish cursor".into()))?;
        let mut done = Republished::default();
        let after = match cursor {
            Cursor::Rows(after) => {
                let page = self.store.list(after, PAGE).await?;
                if let Some((last, _)) = page.last() {
                    done.next = Some(format!("rows:{last}"));
                    // The list is only who to look at: each row is read again in its turn.
                    for (_, listed) in page {
                        if self.settle(&listed.handle).await?.is_some() {
                            done.published += 1;
                        }
                    }
                    return Ok(done);
                }
                ""
            }
            Cursor::Files(after) => after,
        };
        // Only the files themselves tell of one that outlived its row.
        let mut files = self.published.list("/u/").await?;
        files.extend(self.published.list("/data/u/").await?);
        let handles: BTreeSet<&str> = files
            .iter()
            .filter_map(|key| Self::handle_of(key))
            .filter(|handle| *handle > after)
            .collect();
        let mut handles = handles.into_iter();
        let mut last = after;
        for handle in handles.by_ref().take(PAGE) {
            if self.live(handle).await?.is_none() {
                self.settle(handle).await?;
            }
            last = handle;
        }
        done.next = handles.next().map(|_| format!("files:{last}"));
        Ok(done)
    }

    /// The handler of [`PROFILES_REPUBLISH`].
    async fn republish(&self, request: Request) -> Result<Response, Problem> {
        if request.body().is_empty() {
            let count = self.republish_all().await.map_err(storage)?;
            return Ok(json(
                StatusCode::OK,
                &serde_json::json!({ "republished": count }),
            ));
        }
        let unclear = || Problem::new(StatusCode::BAD_REQUEST, "The request is not understood.");
        let batch: Batch = serde_json::from_slice(request.body()).map_err(|_| unclear())?;
        let after = batch.after.as_deref();
        if Cursor::parse(after).is_none() {
            return Err(unclear());
        }
        let done = self.republish_batch(after).await.map_err(storage)?;
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({ "republished": done.published, "next": done.next }),
        ))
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
        self.settle(&profile.handle).await.map_err(storage)?;
        // The account was deleted, or the profile taken down, while this edit ran.
        if self.store.get(&me.user).await.map_err(storage)?.is_none() {
            return Err(Problem::new(StatusCode::UNAUTHORIZED, "Sign in first."));
        }
        if self
            .store
            .taken_down(&profile.handle)
            .await
            .map_err(storage)?
        {
            // A takedown that failed half-way bars the handle but has not marked the row.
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
        let router = router.on(PROFILES_REPUBLISH, move |request| {
            let this = again.clone();
            async move { this.republish(request).await }
        });
        (router, this)
    }
}

impl<S: ProfileStore + 'static, P: PublishStore + 'static> UserData for Rc<Profiles<S, P>> {
    fn name(&self) -> &'static str {
        "profile"
    }

    fn export<'a>(
        &'a self,
        user: &'a str,
    ) -> LocalFuture<'a, Result<serde_json::Value, SiteError>> {
        Box::pin(async move {
            let Some(profile) = self.store.get(user).await? else {
                return Ok(serde_json::Value::Null);
            };
            let mut value = serde_json::to_value(&profile).map_err(SiteError::backend)?;
            // The public file leaves this out; the member is told.
            value["taken_down"] = profile.removed.into();
            Ok(value)
        })
    }

    fn erase<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            // The files first, while the row still says whose they are: a retry can finish.
            let Some(profile) = self.store.get(user).await? else {
                return Ok(());
            };
            let handle = &profile.handle;
            self.unpublish(handle).await?;
            self.store.delete(user).await?;
            // Again without the row: something may have published while it was still there.
            let Err(error) = self.settle(handle).await else {
                return Ok(());
            };
            // Only the row says which files are left, so it goes back for the retry, unless
            // the handle is someone else's by now. If this fails too, `error` still tells.
            if let Ok(None) = self.store.by_handle(handle).await
                && self.store.put(user, &profile).await.is_ok()
                && profile.removed
            {
                let _ = self.store.set_removed(user, true).await;
            }
            Err(error)
        })
    }

    fn account_deleted<'a>(
        &'a self,
        user: &'a str,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            // D1 removed the row with the account, so only the handle still finds the files.
            let deleted = self.store.delete(user).await;
            self.settle(handle).await?;
            deleted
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
    use crate::SiteError;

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

    /// The columns of [`Row`]. A takedown counts even if the row's own mark was not written.
    const COLUMNS: &str = "user_id, handle, bio, updated_at, \
        (removed <> 0 OR handle IN (SELECT handle FROM takedowns)) AS removed";

    fn text(error: worker::Error) -> SiteError {
        worker::console_error!("profiles: {error}");
        SiteError::backend(error)
    }

    impl ProfileStore for D1Profiles {
        fn get<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Profile>, SiteError>> {
            Box::pin(async move {
                let rows: Vec<Row> = self
                    .0
                    .prepare(format!("SELECT {COLUMNS} FROM profiles WHERE user_id = ?1"))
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
        ) -> LocalFuture<'a, Result<(), SiteError>> {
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
        ) -> LocalFuture<'a, Result<Option<(String, Profile)>, SiteError>> {
            #[derive(Deserialize)]
            struct Found {
                user_id: String,
                #[serde(flatten)]
                row: Row,
            }
            Box::pin(async move {
                let rows: Vec<Found> = self
                    .0
                    .prepare(format!("SELECT {COLUMNS} FROM profiles WHERE handle = ?1"))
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

        fn taken_down<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<bool, SiteError>> {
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
        ) -> LocalFuture<'a, Result<(), SiteError>> {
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
        ) -> LocalFuture<'a, Result<Vec<(String, Profile)>, SiteError>> {
            #[derive(Deserialize)]
            struct Listed {
                user_id: String,
                #[serde(flatten)]
                row: Row,
            }
            Box::pin(async move {
                let rows: Vec<Listed> = self
                    .0
                    .prepare(format!(
                        "SELECT {COLUMNS} FROM profiles WHERE removed = 0 \
                         AND handle NOT IN (SELECT handle FROM takedowns) \
                         AND user_id > ?1 ORDER BY user_id LIMIT ?2"
                    ))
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

        fn delete<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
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

    type Moment = LocalFuture<'static, ()>;

    /// Both stores, with something else happening right after a named call: a request that
    /// overlaps this one. Calls are named `list`, `row <handle>`, `save <user>` and
    /// `erase <user>` (the row), `put <key>` and `delete <key>` (a file).
    #[derive(Default)]
    struct Racy {
        rows: MemoryProfiles,
        files: MemoryPublished,
        then: RefCell<Vec<(&'static str, Moment)>>,
        failing: RefCell<Option<&'static str>>,
    }

    impl Racy {
        /// Once, after the next call named `call`.
        fn after(&self, call: &'static str, moment: impl Future<Output = ()> + 'static) {
            self.then.borrow_mut().push((call, Box::pin(moment)));
        }

        /// The next call named `call` fails, once, without doing anything.
        fn fail(&self, call: &'static str) {
            *self.failing.borrow_mut() = Some(call);
        }

        async fn call<T>(
            &self,
            name: String,
            work: impl Future<Output = Result<T, SiteError>>,
        ) -> Result<T, SiteError> {
            if self.failing.borrow().is_some_and(|f| f == name) {
                self.failing.replace(None);
                return Err(SiteError::backend("store unavailable"));
            }
            let done = work.await;
            let next = {
                let mut then = self.then.borrow_mut();
                let at = then.iter().position(|(call, _)| *call == name);
                at.map(|at| then.remove(at).1)
            };
            if let Some(next) = next {
                next.await;
            }
            done
        }
    }

    impl ProfileStore for Racy {
        fn get<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Option<Profile>, SiteError>> {
            self.rows.get(user)
        }

        fn put<'a>(
            &'a self,
            user: &'a str,
            profile: &'a Profile,
        ) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(self.call(format!("save {user}"), self.rows.put(user, profile)))
        }

        fn delete<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(self.call(format!("erase {user}"), self.rows.delete(user)))
        }

        fn by_handle<'a>(
            &'a self,
            handle: &'a str,
        ) -> LocalFuture<'a, Result<Option<(String, Profile)>, SiteError>> {
            Box::pin(self.call(format!("row {handle}"), self.rows.by_handle(handle)))
        }

        fn taken_down<'a>(&'a self, handle: &'a str) -> LocalFuture<'a, Result<bool, SiteError>> {
            self.rows.taken_down(handle)
        }

        fn set_removed<'a>(
            &'a self,
            user: &'a str,
            removed: bool,
        ) -> LocalFuture<'a, Result<(), SiteError>> {
            self.rows.set_removed(user, removed)
        }

        fn list<'a>(
            &'a self,
            after: Option<&'a str>,
            limit: usize,
        ) -> LocalFuture<'a, Result<Vec<(String, Profile)>, SiteError>> {
            Box::pin(self.call("list".into(), self.rows.list(after, limit)))
        }
    }

    impl PublishStore for Racy {
        fn get<'a>(
            &'a self,
            key: &'a str,
        ) -> LocalFuture<'a, Result<Option<Published>, SiteError>> {
            self.files.get(key)
        }

        fn put<'a>(
            &'a self,
            key: &'a str,
            file: Published,
        ) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(self.call(format!("put {key}"), self.files.put(key, file)))
        }

        fn delete<'a>(&'a self, key: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(self.call(format!("delete {key}"), self.files.delete(key)))
        }

        fn list<'a>(&'a self, prefix: &'a str) -> LocalFuture<'a, Result<Vec<String>, SiteError>> {
            self.files.list(prefix)
        }
    }

    type Raced = Rc<Profiles<Rc<Racy>, Rc<Racy>>>;

    const ALICE: [&str; 2] = ["/data/u/alice.json", "/u/alice"];
    const BOB: [&str; 2] = ["/data/u/bob.json", "/u/bob"];

    async fn write(profiles: &Raced, user: &str, handle: &str, bio: &str) -> u16 {
        let mut request = Request::new(serde_json::json!({ "bio": bio }).to_string().into());
        request.extensions_mut().insert(SignedIn {
            user: user.into(),
            handle: handle.into(),
            session: "s".into(),
        });
        match profiles.edit(request).await {
            Ok(response) => response.status().as_u16(),
            Err(problem) => problem.status.as_u16(),
        }
    }

    /// Alice and Bob, both published.
    fn raced() -> (Raced, Rc<Racy>) {
        let store = Rc::new(Racy::default());
        let profiles = Rc::new(Profiles::new(
            store.clone(),
            store.clone(),
            "https://club.test",
            "Club",
            TEMPLATE,
        ));
        for who in ["alice", "bob"] {
            let user = format!("id-{who}");
            assert_eq!(block(write(&profiles, &user, who, "old words")), 200);
        }
        (profiles, store)
    }

    /// Both of Alice's files hold `bio`.
    fn alice_says(store: &Racy, bio: &str) {
        for key in ALICE {
            let file = block(store.files.get(key)).expect("get").expect(key);
            let text = String::from_utf8(file.body).expect("utf8");
            assert!(text.contains(bio), "{key}: {text}");
        }
    }

    /// The moments a republish can be overtaken at: before Alice's files are written, between
    /// the two, and after both.
    const MOMENTS: [&str; 3] = ["list", "put /data/u/alice.json", "put /u/alice"];

    #[test]
    fn an_account_deleted_during_a_republish_stays_unpublished() {
        for moment in MOMENTS {
            let (profiles, store) = raced();
            let other = profiles.clone();
            store.after(moment, async move {
                other.erase("id-alice").await.expect("erase");
            });
            assert_eq!(
                block(profiles.republish_all()).expect("republish"),
                1,
                "{moment}"
            );
            assert_eq!(store.files.keys(), BOB, "{moment}");
        }
    }

    #[test]
    fn a_profile_taken_down_during_a_republish_stays_unpublished() {
        for moment in MOMENTS {
            let (profiles, store) = raced();
            let other = profiles.clone();
            store.after(moment, async move {
                assert!(other.take_down("alice").await.expect("take down"));
            });
            assert_eq!(
                block(profiles.republish_all()).expect("republish"),
                1,
                "{moment}"
            );
            assert_eq!(store.files.keys(), BOB, "{moment}");
        }
    }

    #[test]
    fn a_republish_that_fails_half_way_still_cleans_up_after_a_deleted_account() {
        let (profiles, store) = raced();
        let (other, failing) = (profiles.clone(), store.clone());
        store.after("put /data/u/alice.json", async move {
            other.erase("id-alice").await.expect("erase");
            failing.fail("put /u/alice");
        });
        assert_eq!(block(profiles.republish_all()).expect("republish"), 1);
        assert_eq!(store.files.keys(), BOB);
        // With nothing else going on, the failure is the caller's to see.
        store.fail("put /u/bob");
        assert!(block(profiles.republish_all()).is_err());
    }

    #[test]
    fn a_clean_up_batch_starts_after_the_handle_its_cursor_names() {
        let (profiles, store) = raced();
        block(store.rows.delete("id-alice")).expect("delete");
        let past = block(profiles.republish_batch(Some("files:alice"))).expect("batch");
        assert_eq!(past, Republished::default());
        assert_eq!(store.files.keys(), [ALICE[0], BOB[0], ALICE[1], BOB[1]]);
    }

    #[test]
    fn a_publish_between_the_two_steps_of_an_erase_does_not_outlive_the_account() {
        // Between the files going and the row going, the row still says to publish.
        let between = "delete /data/u/alice.json";
        let (profiles, store) = raced();
        let other = profiles.clone();
        store.after(between, async move {
            assert_eq!(other.republish_all().await.expect("republish"), 2);
        });
        block(profiles.erase("id-alice")).expect("erase");
        assert_eq!(store.files.keys(), BOB, "a republish");

        let (profiles, store) = raced();
        let other = profiles.clone();
        store.after(between, async move {
            assert_eq!(write(&other, "id-alice", "alice", "still here").await, 200);
        });
        block(profiles.erase("id-alice")).expect("erase");
        assert_eq!(store.files.keys(), BOB, "an edit");
    }

    #[test]
    fn an_erase_whose_last_clean_up_fails_can_be_retried() {
        for taken_down in [false, true] {
            let (profiles, store) = raced();
            if taken_down {
                block(profiles.take_down("alice")).expect("take down");
            }
            let (other, failing) = (profiles.clone(), store.clone());
            store.after("delete /data/u/alice.json", async move {
                other.republish_all().await.expect("republish");
            });
            store.after("erase id-alice", async move {
                failing.fail("delete /u/alice");
            });
            assert!(block(profiles.erase("id-alice")).is_err());
            let row = block(store.rows.get("id-alice")).expect("get");
            assert_eq!(
                row.expect("the row is kept for the retry").removed,
                taken_down
            );
            block(profiles.erase("id-alice")).expect("retry");
            assert_eq!(store.files.keys(), BOB);
            assert!(block(store.rows.get("id-alice")).expect("get").is_none());
        }
    }

    #[test]
    fn a_handle_claimed_during_a_republish_keeps_its_new_owners_files() {
        for moment in MOMENTS {
            let (profiles, store) = raced();
            let other = profiles.clone();
            store.after(moment, async move {
                other.erase("id-alice").await.expect("erase");
                assert_eq!(write(&other, "id-a-new", "alice", "new words").await, 200);
            });
            assert_eq!(block(profiles.republish_all()).expect("republish"), 2);
            alice_says(&store, "new words");
        }
        // Claimed while the republish is removing the files of the account that went.
        for clean_up in ["delete /u/alice", "delete /data/u/alice.json"] {
            let (profiles, store) = raced();
            let (other, next) = (profiles.clone(), store.clone());
            store.after("put /u/alice", async move {
                other.erase("id-alice").await.expect("erase");
                next.after(clean_up, async move {
                    assert_eq!(write(&other, "id-a-new", "alice", "new words").await, 200);
                });
            });
            assert_eq!(block(profiles.republish_all()).expect("republish"), 2);
            alice_says(&store, "new words");
        }
    }

    #[test]
    fn a_second_erase_or_take_down_leaves_the_handles_new_owner_alone() {
        // Two deletions of one account overlap; the first finishes and the handle is claimed.
        let (profiles, store) = raced();
        let other = profiles.clone();
        store.after("delete /u/alice", async move {
            other.erase("id-alice").await.expect("erase");
            assert_eq!(write(&other, "id-a-new", "alice", "new words").await, 200);
        });
        block(profiles.erase("id-alice")).expect("erase");
        alice_says(&store, "new words");

        // The same, and then the late one's clean-up fails: the old row must not come back.
        let (profiles, store) = raced();
        let (other, failing) = (profiles.clone(), store.clone());
        store.after("erase id-alice", async move {
            assert_eq!(write(&other, "id-a-new", "alice", "new words").await, 200);
            failing.fail("put /u/alice");
        });
        assert!(block(profiles.erase("id-alice")).is_err());
        assert!(block(store.rows.get("id-alice")).expect("get").is_none());

        // A take-down whose account goes before its files do.
        let (profiles, store) = raced();
        let other = profiles.clone();
        store.after("delete /u/alice", async move {
            other.erase("id-alice").await.expect("erase");
            // Staff lift the bar, so the handle can be used again.
            other.store.rows.1.borrow_mut().clear();
            assert_eq!(write(&other, "id-a-new", "alice", "new words").await, 200);
        });
        block(profiles.take_down("alice")).expect("take down");
        alice_says(&store, "new words");
    }

    #[test]
    fn an_edit_saved_after_the_erase_does_not_outlive_the_account() {
        // D1 deletes the row with the account; a store without that keeps it.
        for cascades in [true, false] {
            let (profiles, store) = raced();
            block(profiles.erase("id-alice")).expect("erase");
            assert_eq!(block(write(&profiles, "id-alice", "alice", "late")), 200);
            if cascades {
                block(store.rows.delete("id-alice")).expect("cascade");
            }
            block(profiles.account_deleted("id-alice", "alice")).expect("clean up");
            assert_eq!(store.files.keys(), BOB, "cascades: {cascades}");
            assert!(block(store.rows.get("id-alice")).expect("get").is_none());
        }
        // The handle was claimed by the time the clean-up runs.
        let (profiles, store) = raced();
        block(profiles.erase("id-alice")).expect("erase");
        assert_eq!(
            block(write(&profiles, "id-a-new", "alice", "new words")),
            200
        );
        block(profiles.account_deleted("id-alice", "alice")).expect("clean up");
        alice_says(&store, "new words");
    }

    #[test]
    fn a_takedown_whose_mark_was_not_written_still_keeps_the_profile_down() {
        let (profiles, store) = raced();
        store.rows.1.borrow_mut().insert("alice".into());
        assert_eq!(block(profiles.republish_all()).expect("republish"), 1);
        assert_eq!(store.files.keys(), BOB);
        let exported = block(profiles.export("id-alice")).expect("export");
        assert_eq!(exported["taken_down"], true);
    }

    #[test]
    fn a_taken_down_row_being_put_back_is_not_published() {
        let (profiles, store) = raced();
        block(profiles.take_down("alice")).expect("take down");
        let failing = store.clone();
        store.after("erase id-alice", async move {
            failing.fail("delete /u/alice");
        });
        // The row is back, and its mark is not yet.
        let (other, seen) = (profiles.clone(), store.clone());
        store.after("save id-alice", async move {
            assert_eq!(other.republish_all().await.expect("republish"), 1);
            assert_eq!(seen.files.keys(), BOB);
        });
        assert!(block(profiles.erase("id-alice")).is_err());
        assert!(store.then.borrow().is_empty(), "the republish ran");
    }

    #[test]
    fn the_next_republish_removes_files_that_outlived_their_row() {
        let (profiles, store) = raced();
        let (other, failing) = (profiles.clone(), store.clone());
        store.after("put /data/u/alice.json", async move {
            other.erase("id-alice").await.expect("erase");
            failing.fail("row alice");
        });
        assert!(block(profiles.republish_all()).is_err());
        assert_eq!(
            store.files.keys(),
            [BOB[0], ALICE[1], BOB[1]],
            "her page is left over"
        );
        assert_eq!(block(profiles.republish_all()).expect("republish"), 1);
        assert_eq!(store.files.keys(), BOB);

        // Either file alone is found, and nothing that is not a profile's is touched.
        let others = ["/data/u/alice.txt", "/u/alice/photo.png"];
        for key in ALICE.into_iter().chain(others) {
            let file = Published {
                body: Vec::new(),
                content_type: "text/plain".into(),
            };
            block(store.files.put(key, file)).expect("put");
            block(profiles.republish_all()).expect("republish");
        }
        assert_eq!(store.files.keys(), [others[0], BOB[0], others[1], BOB[1]]);
    }

    #[test]
    fn edit_rejects_unknown_fields() {
        let err = serde_json::from_str::<Edit>(r#"{"bio":"hi","extra":1}"#)
            .err()
            .unwrap();
        assert!(err.to_string().contains("unknown field"), "{err}");
    }

    #[test]
    fn a_failing_store_is_not_described_to_the_visitor() {
        let problem = storage(SiteError::backend("table users is locked"));
        assert_eq!(problem.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(!problem.detail.contains("users"), "{}", problem.detail);
    }

    /// `members` published profiles, over stores that note every call.
    fn crowd(members: usize) -> (Raced, Rc<Racy>) {
        let store = Rc::new(Racy::default());
        let profiles = Rc::new(Profiles::new(
            store.clone(),
            store.clone(),
            "https://club.test",
            "Club",
            TEMPLATE,
        ));
        for n in 0..members {
            let (user, handle) = (format!("id-{n:03}"), format!("m{n:03}"));
            assert_eq!(block(write(&profiles, &user, &handle, "words")), 200);
        }
        (profiles, store)
    }

    #[test]
    fn a_republish_goes_in_batches_and_resumes_after_a_failure() {
        let (profiles, store) = crowd(PAGE + 1);
        let first = block(profiles.republish_batch(None)).expect("first");
        assert_eq!(first.published, PAGE);
        assert_eq!(first.next.as_deref(), Some("rows:id-099"));

        store.fail("put /u/m100");
        assert!(block(profiles.republish_batch(first.next.as_deref())).is_err());
        let second = block(profiles.republish_batch(first.next.as_deref())).expect("again");
        assert_eq!(second.published, 1);
        assert_eq!(second.next.as_deref(), Some("rows:id-100"));

        // The files are cleaned up in batches too, orphans on either side of a boundary alike.
        for handle in ["aaa", "zzz"] {
            let key = format!("/u/{handle}");
            block(store.files.put(
                &key,
                Published {
                    body: Vec::new(),
                    content_type: "text/html".into(),
                },
            ))
            .expect("leftover");
        }
        let third = block(profiles.republish_batch(second.next.as_deref())).expect("third");
        assert_eq!(third.published, 0);
        assert_eq!(third.next.as_deref(), Some("files:m098"));
        let last = block(profiles.republish_batch(third.next.as_deref())).expect("last");
        assert_eq!(last, Republished::default());
        assert_eq!(store.files.keys().len(), 2 * (PAGE + 1));
    }

    #[test]
    fn the_republish_route_takes_a_cursor_or_does_everything() {
        use serde_json::{Value, json};

        let (profiles, _) = raced();
        // Compared as JSON: the key order depends on what else the workspace builds.
        let call = |body: &str| {
            let request = Request::new(body.as_bytes().to_vec());
            match block(profiles.republish(request)) {
                Ok(response) => (
                    response.status().as_u16(),
                    serde_json::from_slice(response.body()).expect("json"),
                ),
                Err(problem) => (problem.status.as_u16(), Value::Null),
            }
        };
        assert_eq!(call(""), (200, json!({ "republished": 2 })));
        assert_eq!(
            call(r#"{"after":null}"#),
            (200, json!({ "republished": 2, "next": "rows:id-bob" }))
        );
        assert_eq!(
            call(r#"{"after":"rows:id-bob"}"#),
            (200, json!({ "republished": 0, "next": null }))
        );
        for refused in [r#"{"after":"nonsense"}"#, r#"{"later":1}"#, "x"] {
            assert_eq!(call(refused).0, 400, "{refused}");
        }
        assert!(block(profiles.republish_batch(Some("elsewhere:1"))).is_err());
    }

    #[test]
    fn a_take_down_removes_files_that_have_no_profile() {
        let (profiles, store) = raced();
        block(store.rows.delete("id-alice")).expect("delete");
        assert!(!block(profiles.take_down("alice")).expect("take down"));
        assert_eq!(store.files.keys(), BOB);
        // Not a handle, so it names no file.
        assert!(!block(profiles.take_down("../bob")).expect("refused"));
        assert_eq!(store.files.keys(), BOB);
    }
}
