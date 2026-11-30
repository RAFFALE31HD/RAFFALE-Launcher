//! Which URLs the main webview may navigate to (FR-007, research R11).

use url::Url;

/// Build mode of the shell: the Vite dev server is an app origin only in development.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Release,
    Dev(Url),
}

/// `true` only for the application's own origin; everything else must open in the system browser
/// (and only through `social_link_open`) or be refused.
pub fn is_app_origin(url: &Url, mode: &Mode) -> bool {
    let host = url.host_str();
    let packaged = match url.scheme() {
        // macOS / Linux custom protocol.
        "tauri" => host == Some("localhost"),
        // Windows (WebView2) serves the app from http(s)://tauri.localhost.
        "http" | "https" => host == Some("tauri.localhost") && url.port().is_none(),
        _ => false,
    };
    packaged || matches!(mode, Mode::Dev(dev) if same_origin(url, dev))
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn dev() -> Mode {
        Mode::Dev(url("http://localhost:5173"))
    }

    #[test]
    fn allows_packaged_app_origins() {
        for u in [
            "tauri://localhost",
            "tauri://localhost/index.html",
            "http://tauri.localhost/",
            "https://tauri.localhost/assets/x.js",
        ] {
            assert!(is_app_origin(&url(u), &Mode::Release), "{u}");
        }
    }

    #[test]
    fn dev_server_only_in_dev_mode() {
        let u = url("http://localhost:5173/");
        assert!(is_app_origin(&u, &dev()));
        assert!(!is_app_origin(&u, &Mode::Release));
        assert!(!is_app_origin(&url("http://localhost:5174/"), &dev()));
        assert!(!is_app_origin(&url("https://localhost:5173/"), &dev()));
    }

    #[test]
    fn rejects_external_and_dangerous_urls() {
        for u in [
            "https://twitch.tv/raffale",
            "http://tauri.localhost.evil.com/",
            "https://evil-tauri.localhost/",
            "http://tauri.localhost:8080/",
            "tauri://evil",
            "file:///etc/passwd",
            "data:text/html,<script>alert(1)</script>",
            "javascript:alert(1)",
            "about:blank",
            "ftp://tauri.localhost/",
        ] {
            assert!(!is_app_origin(&url(u), &dev()), "{u}");
        }
    }
}
