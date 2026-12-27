//! The start page (`page.html`), one fixed response: it shows that the dongle answers over WebSocket, then sends
//! Chromium to the https app, where WebGPU works, and loads the app's bundle in place in other browsers.

/// Sent before the page, and alone for `HEAD`.
///
/// The policy: scripts, styles and data only from the dongle and the app's origin; no other page may frame this one,
/// which would let it steer the user's clicks into the app.
pub const HEADERS: &str = concat!(
    "HTTP/1.1 200 OK\r\n",
    "Content-Type: text/html; charset=utf-8\r\n",
    "Cache-Control: no-store\r\n",
    "Content-Length: ",
    env!("PORTWRIGHT_PAGE_LEN"),
    "\r\n",
    "Connection: close\r\n",
    "X-Content-Type-Options: nosniff\r\n",
    "Referrer-Policy: no-referrer\r\n",
    "Content-Security-Policy: default-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; ",
    "script-src 'unsafe-inline' 'wasm-unsafe-eval' ",
    env!("PORTWRIGHT_APP_SITE"),
    "; ",
    "style-src 'unsafe-inline' ",
    env!("PORTWRIGHT_APP_SITE"),
    "; ",
    "img-src data: blob: ",
    env!("PORTWRIGHT_APP_SITE"),
    "; font-src ",
    env!("PORTWRIGHT_APP_SITE"),
    "; ",
    "worker-src blob:; connect-src ws: ",
    env!("PORTWRIGHT_APP_SITE"),
    "\r\n",
    "\r\n"
);

/// The page. The version of `portwright_api`, `major.minor`, is in it: the app is published per API version.
/// `build.rs` puts the app's origin in.
pub const BODY: &str = include_str!(concat!(env!("OUT_DIR"), "/page.html"));

#[cfg(test)]
mod tests {
    use super::super::http::{APP_ORIGIN, WS_PATH};
    use super::*;

    /// The page names the API version it was built with, the one the firmware serves.
    #[test]
    fn the_page_asks_for_the_app_of_this_api_version() {
        let version = &portwright_api::PORTWRIGHT_API_FULL_GID.version;
        let bundle = std::format!("/ui/portwright-{}.{}/", version.major.0, version.minor.0);
        assert!(BODY.contains(&bundle), "page.html must load {bundle}");
    }

    #[test]
    fn page_and_policy_name_the_origin_that_may_connect() {
        assert!(BODY.contains(APP_ORIGIN));
        assert!(HEADERS.contains(APP_ORIGIN));
        assert!(BODY.contains(&std::format!("location.host + \"{WS_PATH}\"")));
    }

    /// A browser has the whole page at its last byte and does not wait for the end of the connection.
    #[test]
    fn the_length_is_the_page_s() {
        let line = std::format!("\r\nContent-Length: {}\r\n", BODY.len());
        assert!(HEADERS.contains(&line), "{HEADERS}");
    }

    #[test]
    fn headers_end_with_an_empty_line() {
        assert_eq!(HEADERS.find("\r\n\r\n"), Some(HEADERS.len() - 4));
    }

    extern crate std;
}
