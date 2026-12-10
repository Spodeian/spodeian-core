use spodeian_site::manifest::{SiteManifest, page};

const D: &str = "A description that is comfortably longer than fifty characters.";
const SITE: SiteManifest = SiteManifest {
    pages: &[page("home", "/", "Home", D), page("about", "about", "About", D)],
    ..SiteManifest::DEFAULTS
};
const _: () = SITE.validate();

fn main() {}
