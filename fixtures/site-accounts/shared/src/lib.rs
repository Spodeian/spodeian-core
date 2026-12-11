//! The accounts fixture's site: two pages and the account routes the components call.

use spodeian_site::manifest::{
    ApiRoute, Auth, Brand, Limit, Method, Nav, PageDef, SiteManifest, Trust, page,
};

const fn post(id: &'static str, path: &'static str) -> ApiRoute {
    ApiRoute {
        id,
        method: Method::Post,
        path,
        why: &[Trust::Authority],
        auth: Auth::Public,
        effects: &[],
        limit: Limit::per_minute(60),
    }
}

const fn signed_in(id: &'static str, method: Method, path: &'static str) -> ApiRoute {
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

const fn staff(id: &'static str, method: Method, path: &'static str) -> ApiRoute {
    ApiRoute {
        id,
        method,
        path,
        why: &[Trust::Private],
        auth: Auth::Admin,
        effects: &[],
        limit: Limit::per_minute(6),
    }
}

const PAGES: &[PageDef] = &[
    page(
        "home",
        "/",
        "Home",
        "A small club whose members sign in with passkeys, and can export or delete their data.",
    )
    .sitemap("1.0"),
    page(
        "sign-in",
        "/sign-in",
        "Sign in",
        "Sign in with a passkey or an emailed link, or make an account in a few seconds.",
    )
    .nav(Nav::Primary)
    .sitemap("0.5"),
];

pub static SITE: SiteManifest = SiteManifest {
    id: "club",
    brand: Brand {
        name: "Club",
        ..Brand::EMPTY
    },
    base_url: "https://club.test",
    pages: PAGES,
    api: &[
        post("passkey-register-start", "/api/v1/passkey/register/start"),
        post("passkey-register-finish", "/api/v1/passkey/register/finish"),
        post("passkey-sign-in-start", "/api/v1/passkey/sign-in/start"),
        post("passkey-sign-in-finish", "/api/v1/passkey/sign-in/finish"),
        post("email-link-start", "/api/v1/email/start"),
        post("email-link-finish", "/api/v1/email/finish"),
        signed_in("me", Method::Get, "/api/v1/me"),
        signed_in("sign-out", Method::Post, "/api/v1/me/sign-out"),
        signed_in("export", Method::Get, "/api/v1/me/export"),
        signed_in("delete-account", Method::Post, "/api/v1/me/delete"),
        signed_in("profile-edit", Method::Post, "/api/v1/me/profile"),
        signed_in("report", Method::Post, "/api/v1/report"),
        signed_in("block", Method::Post, "/api/v1/block"),
        signed_in("unblock", Method::Post, "/api/v1/unblock"),
        signed_in("mute", Method::Post, "/api/v1/mute"),
        signed_in("unmute", Method::Post, "/api/v1/unmute"),
        signed_in("relations", Method::Get, "/api/v1/me/relations"),
        ApiRoute {
            limit: Limit::per_minute(30).body_kb(1024),
            ..signed_in("upload", Method::Post, "/api/v1/upload")
        },
        staff("moderation-queue", Method::Get, "/api/v1/admin/reports"),
        staff("moderation-resolve", Method::Post, "/api/v1/admin/resolve"),
        staff(
            "profiles-republish",
            Method::Post,
            "/api/v1/admin/republish",
        ),
    ],
    ..SiteManifest::DEFAULTS
};
const _: () = SITE.validate();
