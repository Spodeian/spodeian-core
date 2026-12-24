//! Image uploads (plan §15.9): the browser resizes and strips metadata first; the Worker
//! checks what arrives, because the browser cannot be trusted. It checks the type (from the
//! bytes, not the name), the size and the dimensions, and stores the file under a random name
//! that is not taken from the client. Files are served by [`Router::serve`](super::Router::serve)
//! with their checked type and `nosniff`.
//!
//! The project declares an `Auth::Session` `POST` route with the id [`UPLOAD`] (its `body_kb`
//! is the size limit), mounts [`Uploads::mount`], serves the prefix `/uploads/`, and registers
//! the uploads with [`Passkeys::holds`](super::Passkeys::holds) so export lists them and
//! deleting the account deletes them.
//!
//! The check reads headers only; it does not decode pixels. A file can still be a damaged or
//! hostile image, which is why it is only ever served as an image with `nosniff`.
//!
//! **Stability: Experimental** · **Contexts: build | worker | native**

use crate::SiteError;
use std::rc::Rc;

use http::{StatusCode, header};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::accounts::UserData;
use super::publish::{PublishStore, Published};
use super::{LocalFuture, Problem, Request, Response, Router, SignedIn, json};

/// Route id: store the request body as an image.
pub const UPLOAD: &str = "upload";

/// Where uploads are served from.
pub const PREFIX: &str = "/uploads/";

/// What an upload may be.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Largest file, in bytes.
    pub max_bytes: usize,
    /// Longest side, in pixels.
    pub max_side: u32,
    /// Most pixels in all.
    pub max_pixels: u64,
    /// Most files one member keeps.
    pub max_files: usize,
}

impl Limits {
    /// 1 MiB, 2048 pixels a side, 4 million pixels, 100 files.
    pub const DEFAULT: Self = Self {
        max_bytes: 1024 * 1024,
        max_side: 2048,
        max_pixels: 4_000_000,
        max_files: 100,
    };
}

/// An image format the Worker accepts.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `image/png`.
    Png,
    /// `image/jpeg`.
    Jpeg,
    /// `image/webp`.
    Webp,
}

impl Kind {
    /// Its `Content-Type`.
    #[must_use]
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }

    const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }
}

/// What was found in the bytes.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Image {
    /// The format.
    pub kind: Kind,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be16(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(
        b.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn le16(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(
        b.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn le24(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at + 3)?;
    Some(u32::from(s[0]) | u32::from(s[1]) << 8 | u32::from(s[2]) << 16)
}

fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    while at + 4 <= b.len() {
        if b[at] != 0xFF {
            return None;
        }
        let marker = b[at + 1];
        // Fill bytes and standalone markers carry no length.
        if marker == 0xFF {
            at += 1;
            continue;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            at += 2;
            continue;
        }
        // Start of scan, or end of image, before any frame header.
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        let length = be16(b, at + 2)? as usize;
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            return Some((be16(b, at + 7)?, be16(b, at + 5)?));
        }
        if length < 2 {
            return None;
        }
        at += 2 + length;
    }
    None
}

fn webp_size(b: &[u8]) -> Option<(u32, u32)> {
    match b.get(12..16)? {
        b"VP8 " if b.get(23..26)? == [0x9D, 0x01, 0x2A] => {
            Some((le16(b, 26)? & 0x3FFF, le16(b, 28)? & 0x3FFF))
        }
        b"VP8L" if *b.get(20)? == 0x2F => {
            let bits = u32::from_le_bytes(b.get(21..25)?.try_into().ok()?);
            Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
        }
        b"VP8X" => Some((le24(b, 24)? + 1, le24(b, 27)? + 1)),
        _ => None,
    }
}

/// What the bytes are, from their first bytes, with their size.
#[must_use]
pub fn sniff(bytes: &[u8]) -> Option<Image> {
    let (kind, (width, height)) =
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR") {
            (Kind::Png, (be32(bytes, 16)?, be32(bytes, 20)?))
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            (Kind::Jpeg, jpeg_size(bytes)?)
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            (Kind::Webp, webp_size(bytes)?)
        } else {
            return None;
        };
    Some(Image {
        kind,
        width,
        height,
    })
}

/// Checks `bytes` against `limits` and the type the client claimed.
///
/// # Errors
/// A [`Problem`] naming what is wrong: not an accepted image, the claimed type differs from
/// the bytes, too large, or too many pixels.
pub fn check(bytes: &[u8], claimed: Option<&str>, limits: &Limits) -> Result<Image, Problem> {
    let refuse = |status, detail: &str| Problem::new(status, detail);
    if bytes.is_empty() {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            "Send the image as the request body.",
        ));
    }
    if bytes.len() > limits.max_bytes {
        return Err(refuse(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The image is too large.",
        ));
    }
    let image = sniff(bytes).ok_or_else(|| {
        refuse(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Only PNG, JPEG and WebP images are accepted.",
        )
    })?;
    // The claimed type is only compared, never trusted.
    let claimed = claimed.and_then(|c| c.split(';').next()).map(str::trim);
    if claimed.is_some_and(|c| !c.eq_ignore_ascii_case(image.kind.mime())) {
        return Err(refuse(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "The file is not the type it says it is.",
        ));
    }
    if image.width == 0
        || image.height == 0
        || image.width > limits.max_side
        || image.height > limits.max_side
        || u64::from(image.width) * u64::from(image.height) > limits.max_pixels
    {
        return Err(refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "The image has too many pixels. Make it smaller.",
        ));
    }
    Ok(image)
}

/// Where one member's uploads live: a hash of the account id, so the public address does not
/// carry the id itself.
fn folder(user: &str) -> String {
    let digest = Sha256::digest(user.as_bytes());
    let name: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{PREFIX}{name}/")
}

/// The upload route over a store.
///
/// **Stability: Experimental** · **Contexts: build | worker | native**
pub struct Uploads<P> {
    files: P,
    limits: Limits,
}

impl<P: PublishStore + 'static> Uploads<P> {
    /// Uploads kept in `files` under `limits`.
    #[must_use]
    pub const fn new(files: P, limits: Limits) -> Self {
        Self { files, limits }
    }

    async fn upload(&self, request: Request) -> Result<Response, Problem> {
        let who = request
            .extensions()
            .get::<SignedIn>()
            .ok_or_else(|| Problem::new(StatusCode::UNAUTHORIZED, "Sign in first."))?;
        let claimed = request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok());
        let image = check(request.body(), claimed, &self.limits)?;
        let folder = folder(&who.user);
        // shortcut: list-then-put, so parallel uploads can overshoot `max_files` by the number
        // in flight; upgrade to a D1 counter if the quota must be exact.
        let held = self.files.list(&folder).await.map_err(storage)?;
        if held.len() >= self.limits.max_files {
            return Err(Problem::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "You have reached the limit of stored images.",
            ));
        }
        // Not derived from anything the client sent.
        let key = format!(
            "{folder}{}.{}",
            Uuid::new_v4().simple(),
            image.kind.extension()
        );
        self.files
            .put(
                &key,
                Published {
                    body: request.body().clone(),
                    content_type: image.kind.mime().into(),
                },
            )
            .await
            .map_err(storage)?;
        Ok(json(
            StatusCode::CREATED,
            &serde_json::json!({ "url": key, "width": image.width, "height": image.height }),
        ))
    }

    /// Sets the handler of [`UPLOAD`]. Returns the uploads too, to register with
    /// [`Passkeys::holds`](super::Passkeys::holds). Files are served from `/uploads/`, so serve
    /// that prefix.
    ///
    /// # Panics
    /// If the site's `upload` route cannot take a body as large as `Limits::max_bytes`: its
    /// `Limit::body_kb` is the real limit, and a smaller one would make `max_bytes` dead.
    pub fn mount(self, router: Router) -> (Router, Rc<Self>) {
        if let Some(route) = router.routes.iter().find(|r| r.id == UPLOAD) {
            assert!(
                route.limit.body_kb as usize * 1024 >= self.limits.max_bytes,
                "the upload route's body_kb is smaller than Limits::max_bytes"
            );
        }
        let this = Rc::new(self);
        let handler = this.clone();
        let router = router.on(UPLOAD, move |request| {
            let this = handler.clone();
            async move { this.upload(request).await }
        });
        (router, this)
    }
}

impl<P: PublishStore + 'static> UserData for Rc<Uploads<P>> {
    fn name(&self) -> &'static str {
        "uploads"
    }

    fn export<'a>(
        &'a self,
        user: &'a str,
    ) -> LocalFuture<'a, Result<serde_json::Value, SiteError>> {
        Box::pin(async move { Ok(serde_json::json!(self.files.list(&folder(user)).await?)) })
    }

    fn erase<'a>(&'a self, user: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
        Box::pin(async move {
            for key in self.files.list(&folder(user)).await? {
                self.files.delete(&key).await?;
            }
            Ok(())
        })
    }
}

/// The store's own message is logged, never shown to the visitor.
fn storage(why: SiteError) -> Problem {
    super::log_failure("uploads", &why);
    Problem::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "Uploads are not available right now.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{ApiRoute, Auth, Limit, Method, SiteManifest, Trust};
    use crate::server::{ApiMode, MemoryPublished, Sessions};

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(width.to_be_bytes());
        b.extend(height.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        b
    }

    fn jpeg(width: u16, height: u16) -> Vec<u8> {
        // SOI, an APP0 segment to skip, then SOF0.
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, 0xC0, 0, 17, 8];
        b.extend(height.to_be_bytes());
        b.extend(width.to_be_bytes());
        b.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        b
    }

    fn webp_lossless(width: u32, height: u32) -> Vec<u8> {
        let bits = (width - 1) | ((height - 1) << 14);
        let mut b = b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0\x2f".to_vec();
        b.extend(bits.to_le_bytes());
        b
    }

    fn webp_extended(width: u32, height: u32) -> Vec<u8> {
        let mut b = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
        b.extend(&(width - 1).to_le_bytes()[..3]);
        b.extend(&(height - 1).to_le_bytes()[..3]);
        b
    }

    const SMALL: Limits = Limits {
        max_bytes: 1000,
        max_side: 100,
        max_pixels: 5000,
        max_files: 2,
    };

    #[test]
    fn each_format_is_read_by_its_bytes_and_each_limit_has_a_failing_case() {
        let ok = |bytes: &[u8], claimed| {
            check(bytes, claimed, &SMALL).map(|i| (i.kind, i.width, i.height))
        };
        assert_eq!(
            ok(&png(40, 30), Some("image/png")).unwrap(),
            (Kind::Png, 40, 30)
        );
        assert_eq!(
            ok(&jpeg(40, 30), Some("image/jpeg; charset=x")).unwrap(),
            (Kind::Jpeg, 40, 30)
        );
        assert_eq!(
            ok(&webp_lossless(40, 30), None).unwrap(),
            (Kind::Webp, 40, 30)
        );
        assert_eq!(
            ok(&webp_extended(40, 30), Some("IMAGE/WEBP")).unwrap(),
            (Kind::Webp, 40, 30)
        );

        let status = |bytes: &[u8], claimed| check(bytes, claimed, &SMALL).unwrap_err().status;
        assert_eq!(status(&[], None), StatusCode::BAD_REQUEST);
        assert_eq!(status(&vec![0; 1001], None), StatusCode::PAYLOAD_TOO_LARGE);
        for text in [
            &b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..],
            b"GIF89a....",
            b"<html>",
            b"MZ\x90\0",
        ] {
            assert_eq!(
                status(text, Some("image/png")),
                StatusCode::UNSUPPORTED_MEDIA_TYPE
            );
        }
        assert_eq!(
            status(&png(40, 30), Some("image/jpeg")),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "label differs from bytes"
        );
        assert_eq!(
            status(&png(40, 30), Some("text/html")),
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        assert_eq!(
            status(&png(101, 10), None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too wide"
        );
        assert_eq!(
            status(&png(10, 101), None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too tall"
        );
        assert_eq!(
            status(&png(99, 99), None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "too many pixels"
        );
        assert_eq!(status(&png(0, 10), None), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            status(&jpeg(500, 500), None),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            status(&png(u32::MAX, u32::MAX), None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "no overflow"
        );
        // Truncated or lying headers are refused, not panicked on.
        for cut in 0..40 {
            let _ = sniff(&png(10, 10)[..cut.min(png(10, 10).len())]);
            let _ = sniff(&jpeg(10, 10)[..cut.min(jpeg(10, 10).len())]);
            let _ = sniff(&webp_lossless(10, 10)[..cut.min(webp_lossless(10, 10).len())]);
        }
        assert_eq!(
            status(&jpeg(10, 10)[..12], None),
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
        assert_eq!(
            status(&[0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xFF, 0, 0], None),
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
    }

    static SITE: SiteManifest = SiteManifest {
        api: &[ApiRoute {
            id: UPLOAD,
            method: Method::Post,
            path: "/upload",
            why: &[Trust::Private],
            auth: Auth::Session,
            effects: &[],
            limit: Limit::per_minute(600),
        }],
        ..SiteManifest::DEFAULTS
    };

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

    fn setup() -> (
        Router,
        Rc<MemoryPublished>,
        Rc<Uploads<Rc<MemoryPublished>>>,
    ) {
        let files = Rc::new(MemoryPublished::default());
        let router = Router::new(&SITE, ApiMode::Preview)
            .sessions(Cookie)
            .serve(PREFIX, files.clone());
        let (router, uploads) = Uploads::new(files.clone(), SMALL).mount(router);
        (router, files, uploads)
    }

    fn send(
        router: &Router,
        method: &str,
        path: &str,
        who: &str,
        kind: &str,
        body: Vec<u8>,
    ) -> (u16, Vec<u8>, http::HeaderMap) {
        let mut request = http::Request::builder()
            .method(method)
            .uri(format!("https://club.test{path}"))
            .header("host", "club.test")
            .header("origin", "https://club.test")
            .header("content-type", kind);
        if !who.is_empty() {
            request = request.header("cookie", format!("u={who}"));
        }
        let response = block(router.handle(request.body(body).expect("request")));
        (
            response.status().as_u16(),
            response.body().clone(),
            response.headers().clone(),
        )
    }

    #[test]
    fn lossy_webp_and_standalone_jpeg_markers_are_read() {
        // VP8: frame tag, start code at 23, 14-bit sizes at 26 and 28.
        let mut vp8 = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0\x9d\x01\x2a".to_vec();
        vp8.extend(40u16.to_le_bytes());
        vp8.extend((30u16 | 0xC000).to_le_bytes());
        let image = check(&vp8, Some("image/webp"), &SMALL).unwrap();
        assert_eq!(
            (image.width, image.height),
            (40, 30),
            "the scale bits are masked off"
        );
        // A restart marker and fill bytes before the frame header carry no length.
        let mut b = vec![
            0xFF, 0xD8, 0xFF, 0xD0, 0xFF, 0xFF, 0xFF, 0xC0, 0, 17, 8, 0, 30, 0, 40,
        ];
        b.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        assert_eq!(sniff(&b).map(|i| (i.width, i.height)), Some((40, 30)));
        // A segment that claims no length, or one longer than the file, is refused.
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0xFF, 0xC0]), None);
        assert_eq!(
            sniff(&[0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xF0, 0xFF, 0xC0, 0, 17]),
            None
        );
        for cut in 0..60 {
            let ext = webp_extended(10, 10);
            let _ = sniff(&ext[..cut.min(ext.len())]);
            let _ = sniff(&vp8[..cut.min(vp8.len())]);
        }
    }

    #[test]
    #[should_panic(expected = "smaller than Limits::max_bytes")]
    fn a_route_that_cannot_take_the_limit_is_refused_when_mounting() {
        // The test site's route keeps the default 16 KiB body.
        let _ = Uploads::new(MemoryPublished::default(), Limits::DEFAULT)
            .mount(Router::new(&SITE, ApiMode::Preview));
    }

    #[test]
    fn stored_under_a_random_name_served_as_the_checked_type_and_gone_with_the_account() {
        let (router, files, uploads) = setup();
        let up = |who: &str, kind: &str, body: Vec<u8>| {
            send(&router, "POST", "/upload", who, kind, body)
        };
        assert_eq!(up("", "image/png", png(10, 10)).0, 401);
        assert_eq!(up("alice", "text/html", png(10, 10)).0, 415);
        assert_eq!(files.keys().len(), 0, "nothing stored for refused uploads");

        let (status, body, _) = up("alice", "image/png", png(10, 10));
        assert_eq!(status, 201);
        let first = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["url"]
            .as_str()
            .unwrap()
            .to_string();
        let second =
            serde_json::from_slice::<serde_json::Value>(&up("alice", "image/png", png(10, 10)).1)
                .unwrap()["url"]
                .as_str()
                .unwrap()
                .to_string();
        assert_ne!(first, second, "the same bytes get different names");
        assert!(
            first.starts_with("/uploads/") && first.ends_with(".png") && !first.contains("alice"),
            "{first}"
        );
        assert_eq!(
            up("alice", "image/png", png(10, 10)).0,
            422,
            "the per-member limit"
        );
        assert_eq!(
            up("bob", "image/jpeg", jpeg(10, 10)).0,
            201,
            "another member has their own"
        );

        let (status, body, headers) = send(&router, "GET", &first, "", "x", vec![]);
        assert_eq!(
            (
                status,
                headers["content-type"].to_str().unwrap(),
                headers["x-content-type-options"].to_str().unwrap()
            ),
            (200, "image/png", "nosniff")
        );
        assert_eq!(body, png(10, 10));

        assert_eq!(
            block(uploads.export("id-alice"))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            2
        );
        block(uploads.erase("id-alice")).unwrap();
        block(uploads.erase("id-alice")).unwrap();
        assert_eq!(send(&router, "GET", &first, "", "x", vec![]).0, 404);
        assert_eq!(files.keys().len(), 1, "only bob's remains");
    }

    #[test]
    fn a_failing_store_is_not_described_to_the_visitor() {
        let problem = storage(SiteError::backend("table users is locked"));
        assert_eq!(problem.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(!problem.detail.contains("users"), "{}", problem.detail);
    }
}
