//! The web origin of the app that the start page loads (`src/net/page.html`). `PORTWRIGHT_DEV_APP_SITE` names another one,
//! so an app that is not published can be tried on a dongle (API-21). A release build refuses it: whoever serves that
//! origin gets the whole API.

use std::path::Path;
use std::{env, fs};

const SITE: &str = "https://scopewright.vhrd.tech";
const VAR: &str = "PORTWRIGHT_DEV_APP_SITE";

fn main() {
    println!("cargo::rerun-if-env-changed={VAR}");
    println!("cargo::rerun-if-changed=src/net/page.html");
    let site = match env::var(VAR) {
        Ok(site) => {
            assert!(
                env::var("PROFILE").as_deref() != Ok("release"),
                "{VAR} is for dev builds: a release loads the app from {SITE} only"
            );
            assert!(
                is_origin(&site),
                "{VAR}={site}: expected scheme, host and port, such as http://10.1.2.2:8000"
            );
            println!("cargo::warning=the start page loads the app from {site} ({VAR})");
            site
        }
        Err(_) => SITE.to_owned(),
    };
    println!("cargo::rustc-env=PORTWRIGHT_APP_SITE={site}");
    let page = fs::read_to_string("src/net/page.html").expect("the start page");
    assert_eq!(
        page.matches(SITE).count(),
        1,
        "page.html names the site once"
    );
    let out = env::var_os("OUT_DIR").expect("cargo sets OUT_DIR");
    let page = page.replace(SITE, &site);
    println!("cargo::rustc-env=PORTWRIGHT_PAGE_LEN={}", page.len());
    fs::write(Path::new(&out).join("page.html"), page).expect("OUT_DIR");
}

/// `http://` or `https://`, then a host and maybe a port: the text goes into the page's script and its policy.
fn is_origin(site: &str) -> bool {
    site.strip_prefix("http://")
        .or_else(|| site.strip_prefix("https://"))
        .is_some_and(|host| {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
        })
}
