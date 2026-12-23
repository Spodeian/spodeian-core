//! A published-file store that fails, seen from outside the crate.

use crate::xtask::SITE;
use spodeian_site::SiteError;
use spodeian_site::server::{ApiMode, LocalFuture, PublishStore, Published, Router};

/// A store that is down.
struct Unreachable;

fn down<'a, T: 'a>() -> LocalFuture<'a, Result<T, SiteError>> {
    Box::pin(async { Err(SiteError::backend("bucket secret-name is gone")) })
}

impl PublishStore for Unreachable {
    fn get<'a>(&'a self, _: &'a str) -> LocalFuture<'a, Result<Option<Published>, SiteError>> {
        down()
    }
    fn put<'a>(&'a self, _: &'a str, _: Published) -> LocalFuture<'a, Result<(), SiteError>> {
        down()
    }
    fn delete<'a>(&'a self, _: &'a str) -> LocalFuture<'a, Result<(), SiteError>> {
        down()
    }
    fn list<'a>(&'a self, _: &'a str) -> LocalFuture<'a, Result<Vec<String>, SiteError>> {
        down()
    }
}

#[test]
fn a_failing_published_store_is_503_and_hides_its_message() {
    let request = http::Request::get("/u/alice")
        .body(Vec::new())
        .expect("request");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime");
    let router = Router::new(&SITE, ApiMode::Live).serve("/u/", Unreachable);
    let response = runtime.block_on(router.handle(request));
    assert_eq!(response.status(), 503);
    assert!(!String::from_utf8_lossy(response.body()).contains("secret-name"));
}
