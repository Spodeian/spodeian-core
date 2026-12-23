//! Report, block and mute, and the staff queue (plan §15.9). Reports name a profile by its
//! handle; staff either dismiss a report or take the profile down, which deletes its
//! published files and stops it being republished. Blocks and mutes are private lists the
//! member reads and the client applies; nothing here tells the other member.
//!
//! The project declares `Auth::Session` `POST` routes with the ids [`REPORT`], [`BLOCK`],
//! [`UNBLOCK`], [`MUTE`] and [`UNMUTE`] (each takes `{"handle"}`, and [`REPORT`] also
//! `"reason"`), an `Auth::Session` `GET` route [`RELATIONS`], and `Auth::Admin` routes
//! [`QUEUE`] (`GET`) and [`RESOLVE`] (`POST {"id", "action": "remove" | "dismiss"}`), mounts
//! [`Moderation::mount`], and registers it with [`Passkeys::holds`](super::Passkeys::holds).
//!
//! **Stability: Experimental** · **Contexts: build | worker | native**

use crate::SiteError;
use std::{cell::RefCell, rc::Rc};

use http::StatusCode;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use web_time::{SystemTime, UNIX_EPOCH};

use super::accounts::{UserData, valid_handle};
use super::profiles::{ProfileStore, Profiles};
use super::publish::PublishStore;
use super::{LocalFuture, Problem, Request, Response, Router, SignedIn, json};

/// Route id: report a profile.
pub const REPORT: &str = "report";
/// Route id: block a member.
pub const BLOCK: &str = "block";
/// Route id: stop blocking a member.
pub const UNBLOCK: &str = "unblock";
/// Route id: mute a member.
pub const MUTE: &str = "mute";
/// Route id: stop muting a member.
pub const UNMUTE: &str = "unmute";
/// Route id: the signed-in member's blocks and mutes.
pub const RELATIONS: &str = "relations";
/// Route id (staff): open reports, oldest first.
pub const QUEUE: &str = "moderation-queue";
/// Route id (staff): dismiss a report or take the profile down.
pub const RESOLVE: &str = "moderation-resolve";

const REASON_MAX: usize = 500;
/// Open reports one queue answer holds.
const QUEUE_PAGE: usize = 100;
/// Open reports one member may have at a time.
pub(crate) const REPORTS_OPEN_MAX: usize = 20;
/// Most blocks (or mutes) one member keeps.
const RELATIONS_MAX: usize = 1000;

/// A report.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// Public id.
    pub id: String,
    /// The reporting account's id; empty once that account is deleted.
    pub reporter: String,
    /// The reported profile's handle.
    pub handle: String,
    /// What the reporter wrote; plain text.
    pub reason: String,
    /// Unix seconds.
    pub at: u64,
}

/// What a member does to another.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// Hidden from them, and they cannot reach the member.
    Block,
    /// Hidden from the member only.
    Mute,
}

impl Relation {
    /// Its name in storage and in JSON.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Mute => "mute",
        }
    }
}

/// How a report ended.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Staff took the profile down.
    Removed,
    /// Staff found nothing to act on.
    Dismissed,
}

impl Outcome {
    /// Its name in storage.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Removed => "removed",
            Self::Dismissed => "dismissed",
        }
    }
}

/// Where reports and relations live.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub trait ModerationStore {
    /// Files a report; `false` if this member already has one open on that profile or has too
    /// many open.
    fn report<'a>(&'a self, report: &'a Report) -> LocalFuture<'a, Result<bool, SiteError>>;
    /// Every report `user` filed, open or closed.
    fn filed<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Vec<Report>, SiteError>>;
    /// Open reports, oldest first.
    fn open_reports(&self, limit: usize) -> LocalFuture<'_, Result<Vec<Report>, SiteError>>;
    /// The open report with this id.
    fn open_report<'a>(&'a self, id: &'a str)
    -> LocalFuture<'a, Result<Option<Report>, SiteError>>;
    /// Closes a report. Every open report on the same profile is closed with it.
    fn close<'a>(
        &'a self,
        handle: &'a str,
        outcome: Outcome,
    ) -> LocalFuture<'a, Result<(), SiteError>>;
    /// Adds a relation; `false` if the member is at the limit.
    fn relate<'a>(
        &'a self,
        user: &'a str,
        kind: Relation,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<bool, SiteError>>;
    /// Removes a relation; nothing if there is none.
    fn unrelate<'a>(
        &'a self,
        user: &'a str,
        kind: Relation,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<(), SiteError>>;
    /// The handles `user` has this relation to.
    fn related<'a>(
        &'a self,
        user: &'a str,
        kind: Relation,
    ) -> LocalFuture<'a, Result<Vec<String>, SiteError>>;
    /// Removes `user`'s relations and detaches them from their reports. Safe to repeat.
    fn forget<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>>;
}

/// Reports and relations in memory.
///
/// **Stability: Experimental** · **Contexts: build | native**
#[derive(Debug, Default)]
pub struct MemoryModeration {
    reports: RefCell<Vec<(Report, Option<Outcome>)>>,
    relations: RefCell<Vec<(String, &'static str, String)>>,
}

impl ModerationStore for MemoryModeration {
    fn report<'a>(&'a self, report: &'a Report) -> LocalFuture<'a, Result<bool, SiteError>> {
        Box::pin(async move {
            let mut all = self.reports.borrow_mut();
            let mine =
                |r: &&(Report, Option<Outcome>)| r.1.is_none() && r.0.reporter == report.reporter;
            let refused = all.iter().filter(mine).count() >= REPORTS_OPEN_MAX
                || all.iter().filter(mine).any(|r| r.0.handle == report.handle);
            if !refused {
                all.push((report.clone(), None));
            }
            Ok(!refused)
        })
    }

    fn filed<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Vec<Report>, SiteError>> {
        Box::pin(async move {
            Ok(self
                .reports
                .borrow()
                .iter()
                .filter(|(r, _)| r.reporter == user)
                .map(|(r, _)| r.clone())
                .collect())
        })
    }

    fn open_reports(&self, limit: usize) -> LocalFuture<'_, Result<Vec<Report>, SiteError>> {
        Box::pin(async move {
            let mut open: Vec<_> = self
                .reports
                .borrow()
                .iter()
                .filter(|(_, state)| state.is_none())
                .map(|(r, _)| r.clone())
                .collect();
            open.sort_by_key(|r| r.at);
            open.truncate(limit);
            Ok(open)
        })
    }

    fn open_report<'a>(
        &'a self,
        id: &'a str,
    ) -> LocalFuture<'a, Result<Option<Report>, SiteError>> {
        Box::pin(async move {
            Ok(self
                .reports
                .borrow()
                .iter()
                .find(|(r, state)| state.is_none() && r.id == id)
                .map(|(r, _)| r.clone()))
        })
    }

    fn close<'a>(
        &'a self,
        handle: &'a str,
        outcome: Outcome,
    ) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            for (r, state) in self.reports.borrow_mut().iter_mut() {
                if state.is_none() && r.handle == handle {
                    *state = Some(outcome);
                }
            }
            Ok(())
        })
    }

    fn relate<'a>(
        &'a self,
        user: &'a str,
        kind: Relation,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<bool, SiteError>> {
        Box::pin(async move {
            let mut all = self.relations.borrow_mut();
            let mine = |r: &&(String, &str, String)| r.0 == user && r.1 == kind.name();
            if all.iter().filter(mine).any(|r| r.2 == handle) {
                return Ok(true);
            }
            if all.iter().filter(mine).count() >= RELATIONS_MAX {
                return Ok(false);
            }
            all.push((user.into(), kind.name(), handle.into()));
            Ok(true)
        })
    }

    fn unrelate<'a>(
        &'a self,
        user: &'a str,
        kind: Relation,
        handle: &'a str,
    ) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            self.relations
                .borrow_mut()
                .retain(|r| !(r.0 == user && r.1 == kind.name() && r.2 == handle));
            Ok(())
        })
    }

    fn related<'a>(
        &'a self,
        user: &'a str,
        kind: Relation,
    ) -> LocalFuture<'a, Result<Vec<String>, SiteError>> {
        Box::pin(async move {
            let mut handles: Vec<_> = self
                .relations
                .borrow()
                .iter()
                .filter(|r| r.0 == user && r.1 == kind.name())
                .map(|r| r.2.clone())
                .collect();
            handles.sort();
            Ok(handles)
        })
    }

    fn forget<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            self.relations.borrow_mut().retain(|r| r.0 != user);
            // Closed reports are gone with the account; open ones stay for staff, unattached.
            self.reports
                .borrow_mut()
                .retain(|(r, state)| !(state.is_some() && r.reporter == user));
            for (r, _) in self.reports.borrow_mut().iter_mut() {
                if r.reporter == user {
                    r.reporter.clear();
                }
            }
            Ok(())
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
    super::log_failure("moderation", &why);
    Problem::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "Moderation is not available right now.",
    )
}

fn me(request: &Request) -> Result<&SignedIn, Problem> {
    request
        .extensions()
        .get::<SignedIn>()
        .ok_or_else(|| Problem::new(StatusCode::UNAUTHORIZED, "Sign in first."))
}

fn body<'a, T: Deserialize<'a>>(request: &'a Request) -> Result<T, Problem> {
    serde_json::from_slice(request.body())
        .map_err(|_| Problem::new(StatusCode::BAD_REQUEST, "The request is not understood."))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    handle: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Complaint {
    handle: String,
    #[serde(default)]
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    id: String,
    action: String,
}

/// The moderation routes over a store, acting on [`Profiles`].
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub struct Moderation<M, S, P> {
    store: M,
    profiles: Rc<Profiles<S, P>>,
}

impl<M, S, P> Moderation<M, S, P>
where
    M: ModerationStore + 'static,
    S: ProfileStore + 'static,
    P: PublishStore + 'static,
{
    /// Moderation of the profiles `profiles` publishes.
    #[must_use]
    pub const fn new(store: M, profiles: Rc<Profiles<S, P>>) -> Self {
        Self { store, profiles }
    }

    async fn report(&self, request: Request) -> Result<Response, Problem> {
        let who = me(&request)?;
        let complaint: Complaint = body(&request)?;
        let handle = valid_handle(&complaint.handle)?;
        let reason = complaint.reason.trim().to_string();
        if reason.chars().count() > REASON_MAX
            || reason.chars().any(|c| c.is_control() && c != '\n')
        {
            return Err(Problem::new(
                StatusCode::BAD_REQUEST,
                format!("The reason must be plain text of at most {REASON_MAX} characters."),
            ));
        }
        if handle == who.handle {
            return Err(Problem::new(
                StatusCode::BAD_REQUEST,
                "You cannot report yourself.",
            ));
        }
        // Reporting something that is not there is answered like reporting something that is,
        // so reports do not reveal which handles exist; it is not kept, so made-up handles
        // cannot fill the queue.
        if !self.profiles.exists(&handle).await.map_err(storage)? {
            return Ok(json(
                StatusCode::OK,
                &serde_json::json!({ "reported": true }),
            ));
        }
        let report = Report {
            id: Uuid::new_v4().simple().to_string(),
            reporter: who.user.clone(),
            handle,
            reason,
            at: now(),
        };
        self.store.report(&report).await.map_err(storage)?;
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({ "reported": true }),
        ))
    }

    async fn relate(
        &self,
        request: Request,
        kind: Relation,
        on: bool,
    ) -> Result<Response, Problem> {
        let who = me(&request)?;
        let target: Target = body(&request)?;
        let handle = valid_handle(&target.handle)?;
        if handle == who.handle {
            return Err(Problem::new(
                StatusCode::BAD_REQUEST,
                "You cannot do that to yourself.",
            ));
        }
        if on {
            if !self
                .store
                .relate(&who.user, kind, &handle)
                .await
                .map_err(storage)?
            {
                return Err(Problem::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "The list is full. Remove someone first.",
                ));
            }
        } else {
            self.store
                .unrelate(&who.user, kind, &handle)
                .await
                .map_err(storage)?;
        }
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({ kind.name(): on }),
        ))
    }

    async fn relations(&self, request: Request) -> Result<Response, Problem> {
        let who = me(&request)?;
        let blocked = self
            .store
            .related(&who.user, Relation::Block)
            .await
            .map_err(storage)?;
        let muted = self
            .store
            .related(&who.user, Relation::Mute)
            .await
            .map_err(storage)?;
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({ "blocked": blocked, "muted": muted }),
        ))
    }

    async fn queue(&self) -> Result<Response, Problem> {
        let open = self.store.open_reports(QUEUE_PAGE).await.map_err(storage)?;
        // The reporter's account id is not shown to the reviewer.
        let open: Vec<_> = open
            .into_iter()
            .map(|r| serde_json::json!({ "id": r.id, "handle": r.handle, "reason": r.reason, "at": r.at }))
            .collect();
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({ "reports": open }),
        ))
    }

    async fn resolve(&self, request: Request) -> Result<Response, Problem> {
        let decision: Decision = body(&request)?;
        let outcome = match decision.action.as_str() {
            "remove" => Outcome::Removed,
            "dismiss" => Outcome::Dismissed,
            _ => {
                return Err(Problem::new(
                    StatusCode::BAD_REQUEST,
                    "The action is remove or dismiss.",
                ));
            }
        };
        let report = self
            .store
            .open_report(&decision.id)
            .await
            .map_err(storage)?
            .ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "No such open report."))?;
        let mut outcome = outcome;
        if outcome == Outcome::Removed {
            // Files first: if closing fails the report stays open and the retry is harmless.
            // A profile that has gone since the report leaves nothing to remove.
            let found = self
                .profiles
                .take_down(&report.handle)
                .await
                .map_err(storage)?;
            if !found {
                outcome = Outcome::Dismissed;
            }
        }
        self.store
            .close(&report.handle, outcome)
            .await
            .map_err(storage)?;
        Ok(json(
            StatusCode::OK,
            &serde_json::json!({ "handle": report.handle, "outcome": outcome.name() }),
        ))
    }

    /// Sets the handlers of the moderation routes (the ones the site declares). Returns the
    /// moderation too, to register with [`Passkeys::holds`](super::Passkeys::holds).
    pub fn mount(self, router: Router) -> (Router, Rc<Self>) {
        let this = Rc::new(self);
        let mut router = router;
        macro_rules! route {
            ($id:expr, $this:ident, $request:ident => $call:expr) => {{
                let $this = this.clone();
                router = router.on($id, move |$request| {
                    let $this = $this.clone();
                    async move { $call.await }
                });
            }};
        }
        route!(REPORT, m, request => m.report(request));
        route!(BLOCK, m, request => m.relate(request, Relation::Block, true));
        route!(UNBLOCK, m, request => m.relate(request, Relation::Block, false));
        route!(MUTE, m, request => m.relate(request, Relation::Mute, true));
        route!(UNMUTE, m, request => m.relate(request, Relation::Mute, false));
        route!(RELATIONS, m, request => m.relations(request));
        route!(QUEUE, m, _request => m.queue());
        route!(RESOLVE, m, request => m.resolve(request));
        (router, this)
    }
}

impl<M, S, P> UserData for Rc<Moderation<M, S, P>>
where
    M: ModerationStore + 'static,
    S: ProfileStore + 'static,
    P: PublishStore + 'static,
{
    fn name(&self) -> &'static str {
        "moderation"
    }

    fn export<'a>(
        &'a self,
        user: &'a str,
    ) -> LocalFuture<'a, Result<serde_json::Value, SiteError>> {
        Box::pin(async move {
            Ok(serde_json::json!({
                "blocked": self.store.related(user, Relation::Block).await?,
                "muted": self.store.related(user, Relation::Mute).await?,
                "reports_filed": self.store.filed(user).await?,
            }))
        })
    }

    fn erase<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move { self.store.forget(user).await })
    }
}

#[cfg(target_arch = "wasm32")]
pub use d1::D1Moderation;

#[cfg(target_arch = "wasm32")]
mod d1 {
    use serde::Deserialize;
    use worker::{D1Database, wasm_bindgen::JsValue};

    use super::{
        LocalFuture, ModerationStore, Outcome, RELATIONS_MAX, REPORTS_OPEN_MAX, Relation, Report,
    };
    use crate::SiteError;

    /// Reports and relations in D1, with the tables of
    /// [`ACCOUNTS_SCHEMA`](super::super::ACCOUNTS_SCHEMA).
    ///
    /// **Stability: Experimental** · **Contexts: worker**
    pub struct D1Moderation(pub D1Database);

    #[derive(Deserialize)]
    struct Row {
        id: String,
        reporter: String,
        handle: String,
        reason: String,
        at: u64,
    }

    #[derive(Deserialize)]
    struct Handle {
        handle: String,
    }

    #[derive(Deserialize)]
    struct Count {
        n: u64,
    }

    impl From<Row> for Report {
        fn from(r: Row) -> Self {
            Self {
                id: r.id,
                reporter: r.reporter,
                handle: r.handle,
                reason: r.reason,
                at: r.at,
            }
        }
    }

    fn text(error: worker::Error) -> SiteError {
        worker::console_error!("moderation: {error}");
        SiteError::backend(error)
    }

    impl D1Moderation {
        async fn rows<T: for<'de> Deserialize<'de>>(
            &self,
            sql: &str,
            values: &[JsValue],
        ) -> Result<Vec<T>, SiteError> {
            self.0
                .prepare(sql)
                .bind(values)
                .map_err(text)?
                .all()
                .await
                .and_then(|result| result.results())
                .map_err(text)
        }

        async fn run(&self, sql: &str, values: &[JsValue]) -> Result<(), SiteError> {
            self.0
                .prepare(sql)
                .bind(values)
                .map_err(text)?
                .run()
                .await
                .map(|_| ())
                .map_err(text)
        }
    }

    impl ModerationStore for D1Moderation {
        fn report<'a>(&'a self, report: &'a Report) -> LocalFuture<'a, Result<bool, SiteError>> {
            Box::pin(async move {
                let open: Vec<Count> = self
                    .rows(
                        "SELECT COUNT(*) AS n FROM reports WHERE reporter = ?1 AND state = 'open'",
                        &[report.reporter.as_str().into()],
                    )
                    .await?;
                if open.first().is_some_and(|c| c.n >= REPORTS_OPEN_MAX as u64) {
                    return Ok(false);
                }
                let before: Vec<Count> = self
                    .rows(
                        "SELECT COUNT(*) AS n FROM reports WHERE reporter = ?1 AND handle = ?2 AND state = 'open'",
                        &[report.reporter.as_str().into(), report.handle.as_str().into()],
                    )
                    .await?;
                if before.first().is_some_and(|c| c.n > 0) {
                    return Ok(false);
                }
                // The unique index settles a race between two requests.
                let inserted = self
                    .run(
                        "INSERT INTO reports (id, reporter, handle, reason, at, state) VALUES (?1, ?2, ?3, ?4, ?5, 'open')",
                        &[
                            report.id.as_str().into(),
                            report.reporter.as_str().into(),
                            report.handle.as_str().into(),
                            report.reason.as_str().into(),
                            JsValue::from(report.at as f64),
                        ],
                    )
                    .await;
                match inserted {
                    Ok(()) => Ok(true),
                    // A second request won the race; the one report stands.
                    Err(error) if error.to_string().contains("UNIQUE") => Ok(false),
                    Err(error) => Err(error),
                }
            })
        }

        fn filed<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<Vec<Report>, SiteError>> {
            Box::pin(async move {
                let rows: Vec<Row> = self
                    .rows(
                        "SELECT id, reporter, handle, reason, at FROM reports WHERE reporter = ?1 ORDER BY at, id",
                        &[user.into()],
                    )
                    .await?;
                Ok(rows.into_iter().map(Report::from).collect())
            })
        }

        fn open_reports(&self, limit: usize) -> LocalFuture<'_, Result<Vec<Report>, SiteError>> {
            Box::pin(async move {
                let rows: Vec<Row> = self
                    .rows(
                        "SELECT id, reporter, handle, reason, at FROM reports WHERE state = 'open' ORDER BY at, id LIMIT ?1",
                        &[JsValue::from(limit as f64)],
                    )
                    .await?;
                Ok(rows.into_iter().map(Report::from).collect())
            })
        }

        fn open_report<'a>(
            &'a self,
            id: &'a str,
        ) -> LocalFuture<'a, Result<Option<Report>, SiteError>> {
            Box::pin(async move {
                let rows: Vec<Row> = self
                    .rows(
                        "SELECT id, reporter, handle, reason, at FROM reports WHERE id = ?1 AND state = 'open'",
                        &[id.into()],
                    )
                    .await?;
                Ok(rows.into_iter().next().map(Report::from))
            })
        }

        fn close<'a>(
            &'a self,
            handle: &'a str,
            outcome: Outcome,
        ) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(async move {
                self.run(
                    "UPDATE reports SET state = ?2 WHERE handle = ?1 AND state = 'open'",
                    &[handle.into(), outcome.name().into()],
                )
                .await
            })
        }

        fn relate<'a>(
            &'a self,
            user: &'a str,
            kind: Relation,
            handle: &'a str,
        ) -> LocalFuture<'a, Result<bool, SiteError>> {
            Box::pin(async move {
                let held: Vec<Count> = self
                    .rows(
                        "SELECT COUNT(*) AS n FROM relations WHERE user_id = ?1 AND kind = ?2",
                        &[user.into(), kind.name().into()],
                    )
                    .await?;
                if held.first().is_some_and(|c| c.n >= RELATIONS_MAX as u64) {
                    // Already holding this one is still a success.
                    let same: Vec<Count> = self
                        .rows(
                            "SELECT COUNT(*) AS n FROM relations WHERE user_id = ?1 AND kind = ?2 AND handle = ?3",
                            &[user.into(), kind.name().into(), handle.into()],
                        )
                        .await?;
                    return Ok(same.first().is_some_and(|c| c.n > 0));
                }
                self.run(
                    "INSERT OR IGNORE INTO relations (user_id, kind, handle) VALUES (?1, ?2, ?3)",
                    &[user.into(), kind.name().into(), handle.into()],
                )
                .await?;
                Ok(true)
            })
        }

        fn unrelate<'a>(
            &'a self,
            user: &'a str,
            kind: Relation,
            handle: &'a str,
        ) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(async move {
                self.run(
                    "DELETE FROM relations WHERE user_id = ?1 AND kind = ?2 AND handle = ?3",
                    &[user.into(), kind.name().into(), handle.into()],
                )
                .await
            })
        }

        fn related<'a>(
            &'a self,
            user: &'a str,
            kind: Relation,
        ) -> LocalFuture<'a, Result<Vec<String>, SiteError>> {
            Box::pin(async move {
                let rows: Vec<Handle> = self
                    .rows(
                        "SELECT handle FROM relations WHERE user_id = ?1 AND kind = ?2 ORDER BY handle",
                        &[user.into(), kind.name().into()],
                    )
                    .await?;
                Ok(rows.into_iter().map(|r| r.handle).collect())
            })
        }

        fn forget<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
            Box::pin(async move {
                self.run("DELETE FROM relations WHERE user_id = ?1", &[user.into()])
                    .await?;
                // Closed reports go with the account. Open ones keep their text for staff and
                // lose the reporter's id (the unique index ignores an empty reporter).
                self.run(
                    "DELETE FROM reports WHERE reporter = ?1 AND state <> 'open'",
                    &[user.into()],
                )
                .await?;
                self.run(
                    "UPDATE reports SET reporter = '' WHERE reporter = ?1",
                    &[user.into()],
                )
                .await
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{ApiRoute, Auth, Limit, Method, SiteManifest, Trust};
    use crate::server::profiles::{MemoryProfiles, PROFILE_EDIT};
    use crate::server::{ApiMode, MemoryPublished, Sessions};

    const fn route(id: &'static str, method: Method, path: &'static str, auth: Auth) -> ApiRoute {
        ApiRoute {
            id,
            method,
            path,
            why: &[Trust::Private],
            auth,
            effects: &[],
            limit: Limit::per_minute(600),
        }
    }

    static SITE: SiteManifest = SiteManifest {
        api: &[
            route(PROFILE_EDIT, Method::Post, "/profile", Auth::Session),
            route(REPORT, Method::Post, "/report", Auth::Session),
            route(BLOCK, Method::Post, "/block", Auth::Session),
            route(UNBLOCK, Method::Post, "/unblock", Auth::Session),
            route(MUTE, Method::Post, "/mute", Auth::Session),
            route(UNMUTE, Method::Post, "/unmute", Auth::Session),
            route(RELATIONS, Method::Get, "/relations", Auth::Session),
            route(QUEUE, Method::Get, "/queue", Auth::Admin),
            route(RESOLVE, Method::Post, "/resolve", Auth::Admin),
        ],
        ..SiteManifest::DEFAULTS
    };

    /// `cookie: u=<handle>` is signed in as that handle; `staff` marks staff.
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

    type Mod = Moderation<MemoryModeration, Rc<MemoryProfiles>, Rc<MemoryPublished>>;

    struct Setup {
        router: Router,
        files: Rc<MemoryPublished>,
        profiles: Rc<Profiles<Rc<MemoryProfiles>, Rc<MemoryPublished>>>,
        moderation: Rc<Mod>,
    }

    fn setup() -> Setup {
        let files = Rc::new(MemoryPublished::default());
        let profiles = Profiles::new(
            Rc::new(MemoryProfiles::default()),
            files.clone(),
            "https://club.test",
            "Club",
            "<title>{{title}}</title>{{description}}{{canonical}}{{noscript}}",
        );
        let router = Router::new(&SITE, ApiMode::Preview)
            .sessions(Cookie)
            .admin(|request| request.headers().contains_key("x-staff"))
            .serve("/u/", files.clone())
            .serve("/data/", files.clone());
        let (router, profiles) = profiles.mount(router);
        let (router, moderation) =
            Moderation::new(MemoryModeration::default(), profiles.clone()).mount(router);
        Setup {
            router,
            files,
            profiles,
            moderation,
        }
    }

    fn send(
        s: &Setup,
        method: &str,
        path: &str,
        who: &str,
        staff: bool,
        body: &str,
    ) -> (u16, serde_json::Value) {
        let mut request = http::Request::builder()
            .method(method)
            .uri(format!("https://club.test{path}"))
            .header("host", "club.test")
            .header("origin", "https://club.test");
        if !who.is_empty() {
            request = request.header("cookie", format!("u={who}"));
        }
        if staff {
            request = request.header("x-staff", "1");
        }
        let response = block(
            s.router
                .handle(request.body(body.as_bytes().to_vec()).expect("request")),
        );
        let status = response.status().as_u16();
        (
            status,
            serde_json::from_slice(response.body()).unwrap_or(serde_json::Value::Null),
        )
    }

    fn post(s: &Setup, path: &str, who: &str, body: serde_json::Value) -> u16 {
        send(s, "POST", path, who, false, &body.to_string()).0
    }

    fn queue(s: &Setup) -> Vec<serde_json::Value> {
        send(s, "GET", "/queue", "", true, "").1["reports"]
            .as_array()
            .expect("reports")
            .clone()
    }

    fn page_status(s: &Setup, handle: &str) -> u16 {
        send(s, "GET", &format!("/u/{handle}"), "", false, "").0
    }

    #[test]
    fn reports_are_checked_deduplicated_and_shown_to_staff_without_the_reporter() {
        let s = setup();
        let report = |who: &str, handle: &str, reason: &str| {
            post(
                &s,
                "/report",
                who,
                serde_json::json!({ "handle": handle, "reason": reason }),
            )
        };
        assert_eq!(report("", "mallory", "x"), 401);
        assert_eq!(report("alice", "alice", "x"), 400, "not yourself");
        assert_eq!(report("alice", "BAD HANDLE", "x"), 400);
        assert_eq!(report("alice", "mallory", &"a".repeat(501)), 400);
        assert_eq!(report("alice", "mallory", "bad\u{7}"), 400);
        post(
            &s,
            "/profile",
            "mallory",
            serde_json::json!({ "bio": "hi" }),
        );
        assert_eq!(report("alice", "mallory", "spam <b>"), 200);
        assert_eq!(
            report("alice", "mallory", "again"),
            200,
            "a repeat is accepted but not queued twice"
        );
        assert_eq!(report("bob", "mallory", "spam too"), 200);
        assert_eq!(
            report("bob", "nobody-here", "x"),
            200,
            "no hint whether a handle exists"
        );

        assert_eq!(
            send(&s, "GET", "/queue", "alice", false, "").0,
            403,
            "staff only"
        );
        let open = queue(&s);
        assert_eq!(
            open.len(),
            2,
            "a report on a handle with no profile is not kept"
        );
        assert!(open.iter().all(|r| r.get("reporter").is_none()), "{open:?}");
        assert_eq!(
            open[0]["reason"], "spam <b>",
            "plain text, escaped by whoever renders it"
        );
    }

    #[test]
    fn removing_unpublishes_stops_republishing_and_locks_the_profile() {
        let s = setup();
        let bio =
            |who: &str, text: &str| post(&s, "/profile", who, serde_json::json!({ "bio": text }));
        assert_eq!(bio("mallory", "buy now"), 200);
        assert_eq!(bio("carol", "fine"), 200);
        assert_eq!(page_status(&s, "mallory"), 200);
        post(
            &s,
            "/report",
            "alice",
            serde_json::json!({ "handle": "mallory", "reason": "spam" }),
        );
        post(
            &s,
            "/report",
            "bob",
            serde_json::json!({ "handle": "mallory", "reason": "spam" }),
        );
        let id = queue(&s)[0]["id"].as_str().expect("id").to_string();

        let resolve = |staff: bool, body: serde_json::Value| {
            send(&s, "POST", "/resolve", "", staff, &body.to_string()).0
        };
        assert_eq!(
            resolve(false, serde_json::json!({ "id": id, "action": "remove" })),
            403
        );
        assert_eq!(
            resolve(
                true,
                serde_json::json!({ "id": id, "action": "delete-all" })
            ),
            400
        );
        assert_eq!(
            resolve(
                true,
                serde_json::json!({ "id": "nope", "action": "remove" })
            ),
            404
        );
        assert_eq!(page_status(&s, "mallory"), 200, "nothing happened yet");

        assert_eq!(
            resolve(true, serde_json::json!({ "id": id, "action": "remove" })),
            200
        );
        assert_eq!(page_status(&s, "mallory"), 404);
        assert_eq!(
            send(&s, "GET", "/data/u/mallory.json", "", false, "").0,
            404
        );
        assert_eq!(page_status(&s, "carol"), 200, "others are untouched");
        assert!(
            queue(&s).is_empty(),
            "every report on that profile is closed with it"
        );
        assert_eq!(
            resolve(true, serde_json::json!({ "id": id, "action": "remove" })),
            404,
            "closed"
        );

        // A bulk republish does not bring it back, and the member cannot edit it back.
        assert_eq!(block(s.profiles.republish_all()).expect("republish"), 1);
        assert_eq!(page_status(&s, "mallory"), 404);
        assert_eq!(bio("mallory", "I am back"), 403);
        assert_eq!(s.files.keys(), ["/data/u/carol.json", "/u/carol"]);
    }

    #[test]
    fn dismissing_closes_the_report_and_keeps_the_profile() {
        let s = setup();
        post(
            &s,
            "/profile",
            "carol",
            serde_json::json!({ "bio": "fine" }),
        );
        post(
            &s,
            "/report",
            "alice",
            serde_json::json!({ "handle": "carol", "reason": "dislike" }),
        );
        let id = queue(&s)[0]["id"].as_str().expect("id").to_string();
        let body = serde_json::json!({ "id": id, "action": "dismiss" }).to_string();
        assert_eq!(send(&s, "POST", "/resolve", "", true, &body).0, 200);
        assert!(queue(&s).is_empty());
        assert_eq!(page_status(&s, "carol"), 200);
        // A new report on the same profile is allowed once the first is closed.
        assert_eq!(
            post(
                &s,
                "/report",
                "alice",
                serde_json::json!({ "handle": "carol", "reason": "again" })
            ),
            200
        );
        assert_eq!(queue(&s).len(), 1);
    }

    #[test]
    fn blocks_and_mutes_are_private_lists_that_export_and_erase() {
        let s = setup();
        let ask = |path: &str, who: &str, handle: &str| {
            post(&s, path, who, serde_json::json!({ "handle": handle }))
        };
        assert_eq!(ask("/block", "", "bob"), 401);
        assert_eq!(ask("/block", "alice", "alice"), 400);
        assert_eq!(ask("/mute", "alice", "x"), 400, "too short to be a handle");
        assert_eq!(ask("/block", "alice", "bob"), 200);
        assert_eq!(
            ask("/block", "alice", "bob"),
            200,
            "twice is the same as once"
        );
        assert_eq!(ask("/mute", "alice", "carol"), 200);
        assert_eq!(ask("/block", "bob", "alice"), 200);
        let lists = send(&s, "GET", "/relations", "alice", false, "").1;
        assert_eq!(
            lists,
            serde_json::json!({ "blocked": ["bob"], "muted": ["carol"] })
        );
        assert_eq!(ask("/unblock", "alice", "bob"), 200);
        assert_eq!(ask("/unmute", "alice", "carol"), 200);
        assert_eq!(
            send(&s, "GET", "/relations", "alice", false, "").1,
            serde_json::json!({ "blocked": [], "muted": [] })
        );

        ask("/mute", "alice", "carol");
        post(
            &s,
            "/profile",
            "mallory",
            serde_json::json!({ "bio": "hi" }),
        );
        let file = |reason: &str| {
            post(
                &s,
                "/report",
                "alice",
                serde_json::json!({ "handle": "mallory", "reason": reason }),
            )
        };
        file("spam");
        let exported = block(s.moderation.export("id-alice")).expect("export");
        assert_eq!(
            exported["reports_filed"][0]["reason"], "spam",
            "the member sees what they wrote"
        );
        let first = queue(&s)[0]["id"].as_str().expect("id").to_string();
        let body = serde_json::json!({ "id": first, "action": "dismiss" }).to_string();
        send(&s, "POST", "/resolve", "", true, &body);
        file("again");
        assert_eq!(
            block(s.moderation.export("id-alice")).expect("export")["muted"],
            serde_json::json!(["carol"])
        );
        block(s.moderation.erase("id-alice")).expect("erase");
        block(s.moderation.erase("id-alice")).expect("and again");
        assert_eq!(
            block(s.moderation.export("id-alice")).expect("export")["muted"],
            serde_json::json!([])
        );
        assert_eq!(
            send(&s, "GET", "/relations", "bob", false, "").1["blocked"],
            serde_json::json!(["alice"]),
            "others keep theirs"
        );
        let open = block(s.moderation.store.open_reports(10)).expect("open");
        assert_eq!(
            open.len(),
            1,
            "the open report stays for staff; the closed one is gone"
        );
        assert_eq!(
            open[0].reporter, "",
            "but is no longer tied to the deleted account"
        );
    }

    #[test]
    fn a_takedown_survives_deleting_the_account_and_signing_up_again() {
        let s = setup();
        post(
            &s,
            "/profile",
            "mallory",
            serde_json::json!({ "bio": "buy now" }),
        );
        post(
            &s,
            "/report",
            "alice",
            serde_json::json!({ "handle": "mallory", "reason": "spam" }),
        );
        let id = queue(&s)[0]["id"].as_str().expect("id").to_string();
        let body = serde_json::json!({ "id": id, "action": "remove" }).to_string();
        assert_eq!(send(&s, "POST", "/resolve", "", true, &body).0, 200);
        // The member deletes their account, then registers the same handle again.
        block(s.profiles.erase("id-mallory")).expect("erase");
        let again = |who: &str| post(&s, "/profile", who, serde_json::json!({ "bio": "back" }));
        assert_eq!(again("mallory"), 403, "the handle stays barred");
        assert_eq!(page_status(&s, "mallory"), 404);
        assert_eq!(again("someone-else"), 200);
        // A report on a profile that has gone since is closed as dismissed, not removed.
        post(
            &s,
            "/report",
            "alice",
            serde_json::json!({ "handle": "someone-else", "reason": "x" }),
        );
        block(s.profiles.erase("id-someone-else")).expect("erase");
        let id = queue(&s)[0]["id"].as_str().expect("id").to_string();
        let body = serde_json::json!({ "id": id, "action": "remove" }).to_string();
        assert_eq!(
            send(&s, "POST", "/resolve", "", true, &body).1["outcome"],
            "dismissed"
        );
    }

    #[test]
    fn reports_per_member_are_capped() {
        let s = setup();
        for n in 0..REPORTS_OPEN_MAX + 3 {
            let handle = format!("target{n:02}");
            post(&s, "/profile", &handle, serde_json::json!({ "bio": "x" }));
            post(
                &s,
                "/report",
                "alice",
                serde_json::json!({ "handle": handle, "reason": "x" }),
            );
        }
        assert_eq!(queue(&s).len(), REPORTS_OPEN_MAX);
    }

    #[test]
    fn target_rejects_unknown_fields() {
        let err = serde_json::from_str::<Target>(r#"{"handle":"alice","extra":1}"#)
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
}
