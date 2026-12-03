//! chAthena on the desktop: one window on the site, nothing bundled.
//!
//! The site does everything; the shell only does what a webview cannot:
//! - the Google, GitHub and Apple sign-ins run in the system browser, which
//!   hands a one-time code back on 127.0.0.1 (`lib/domain/desktop.ts` in the
//!   web app has the whole exchange);
//! - links that open a new window go to the system browser, except the site's
//!   own pages, which open in this window;
//! - files the site offers are saved to the Downloads folder;
//! - a newer signed build is offered in a native dialog (`update.rs`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;

mod update;

const SITE: &str = "https://app.chathena.com";
const MAIN: &str = "main";

/// The site the window shows. A debug build may point at a local server with
/// `CHATHENA_DESKTOP_URL`; a release build always shows the site.
fn home() -> Url {
    #[cfg(debug_assertions)]
    if let Some(url) = std::env::var("CHATHENA_DESKTOP_URL")
        .ok()
        .and_then(|u| Url::parse(&u).ok())
    {
        return url;
    }
    Url::parse(SITE).expect("SITE is a valid URL")
}

/// Whether a URL leaves the app for the system browser.
///
/// Navigation stays in the window whatever the host: on macOS the handler also
/// sees every iframe, and Stripe's card checks load a bank's page in one. What
/// leaves is the browser sign-in (`/desktop/`) and schemes a webview cannot
/// open (mail, store install links).
fn leaves(url: &Url, home: &Url) -> bool {
    match url.scheme() {
        "http" | "https" => url.origin() == home.origin() && url.path().starts_with("/desktop/"),
        "about" | "data" | "blob" => false,
        _ => true,
    }
}

fn open_outside(app: &AppHandle, url: &Url) {
    #[cfg(debug_assertions)]
    eprintln!("opening outside: {url}");
    if let Err(e) = app.opener().open_url(url.as_str(), None::<&str>) {
        eprintln!("could not open {url}: {e}");
    }
}

/// A one-time code is base64url, 43 to 128 characters (`isCode` on the site).
fn valid_code(code: &str) -> bool {
    (43..=128).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Listens on 127.0.0.1 for the browser handing back a sign-in code, and
/// returns the port, which the page learns before any of its scripts run.
fn listen(app: AppHandle, home: Url) -> std::io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    std::thread::spawn(move || {
        // One thread per connection: browsers open speculative connections
        // that never send a request, and the real one must not queue behind.
        for stream in listener.incoming().flatten() {
            let (app, home) = (app.clone(), home.clone());
            std::thread::spawn(move || match answer(&app, &home, stream) {
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => eprintln!("sign-in callback failed: {e}"),
                Ok(()) => {}
            });
        }
    });
    Ok(port)
}

fn answer(app: &AppHandle, home: &Url, mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut line = String::new();
    BufReader::new(Read::by_ref(&mut stream).take(8192)).read_line(&mut line)?;

    // "GET /callback?code=... HTTP/1.1"
    let target = line.split_whitespace().nth(1).unwrap_or("");
    let code = Url::parse(&format!("http://127.0.0.1{target}"))
        .ok()
        .filter(|u| u.path() == "/callback")
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "code")
                .map(|(_, v)| v.into_owned())
        })
        .filter(|c| valid_code(c));

    let Some(code) = code else {
        stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )?;
        return Ok(());
    };

    // The browser lands on the site's own page, in the client's language.
    let done = home
        .join("/desktop/done")
        .map_or_else(|_| SITE.to_string(), String::from);
    write!(
        stream,
        "HTTP/1.1 303 See Other\r\nLocation: {done}\r\nCache-Control: no-store\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )?;

    if let Some(window) = app.get_webview_window(MAIN) {
        // `code` is base64url only (checked above): safe inside quotes.
        let _ = window.eval(format!(
            "window.__chathenaDesktopCode && window.__chathenaDesktopCode('{code}')"
        ));
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    Ok(())
}

/// Where a download goes: the Downloads folder, under the name the site gave
/// it, numbered rather than overwriting a file already there.
fn download_path(app: &AppHandle, suggested: &Path) -> Option<PathBuf> {
    let dir = app.path().download_dir().ok()?;
    let name = suggested
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "download".into());
    let candidate = dir.join(&name);
    if !candidate.exists() {
        return Some(candidate);
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.clone(), String::new()),
    };
    (1..1000)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
}

fn main() {
    tauri::Builder::default()
        // Its default script takes `target="_blank"` clicks over and opens them
        // through IPC, which a remote page may not call: they did nothing.
        // Without it the webview asks `on_new_window`, which decides below.
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let handle = app.handle().clone();
            let home = home();
            let port = listen(handle.clone(), home.clone())?;

            // Only the site learns the port, not a page it navigates to. The
            // version and `updates` tell it this shell updates itself, so it
            // does not offer the download again.
            let announce = format!(
                "if (location.origin === {origin:?}) window.__CHATHENA_DESKTOP__ = Object.freeze({{ port: {port}, version: {version:?}, updates: true }});",
                origin = home.origin().ascii_serialization(),
                version = app.package_info().version.to_string(),
            );

            update::watch(handle.clone());

            let nav_home = home.clone();
            let nav_handle = handle.clone();
            let popup_home = home.clone();
            let popup_handle = handle.clone();
            let download_handle = handle.clone();

            WebviewWindowBuilder::new(app, MAIN, WebviewUrl::External(home.clone()))
                .title("chAthena")
                .inner_size(1280.0, 820.0)
                .min_inner_size(420.0, 600.0)
                .initialization_script(announce)
                .on_navigation(move |url| {
                    if leaves(url, &nav_home) {
                        open_outside(&nav_handle, url);
                        return false;
                    }
                    true
                })
                .on_new_window(move |url, _features| {
                    let ours = url.origin() == popup_home.origin()
                        && !url.path().starts_with("/desktop/");
                    match popup_handle.get_webview_window(MAIN) {
                        Some(window) if ours => {
                            let _ = window.navigate(url);
                        }
                        _ => open_outside(&popup_handle, &url),
                    }
                    NewWindowResponse::Deny
                })
                .on_download(move |_webview, event| {
                    if let DownloadEvent::Requested { destination, .. } = event {
                        match download_path(&download_handle, destination) {
                            Some(path) => *destination = path,
                            None => return false,
                        }
                    }
                    true
                })
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("chAthena could not start");
}
