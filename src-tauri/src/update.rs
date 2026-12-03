//! Updates: the shell asks before replacing itself.
//!
//! It checks the manifest named in `tauri.conf.json` (`plugins.updater`) at
//! launch and then every `CHECK_EVERY`. When a newer signed build is listed, a
//! native dialog in the system's language offers to install it and restart. A
//! version the user put off is not offered again until the next launch.
//! A failed check (offline, no manifest yet) stays silent.

use std::time::Duration;

use tauri::AppHandle;
#[cfg(debug_assertions)]
use tauri::Url;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_updater::UpdaterExt;

/// Time between two checks while the app stays open.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

struct Texts {
    title: &'static str,
    body: &'static str,
    install: &'static str,
    later: &'static str,
    failed: &'static str,
}

/// The site's three languages, read from the system; English otherwise.
fn texts() -> Texts {
    let locale = sys_locale::get_locale().unwrap_or_default().to_lowercase();
    if locale.starts_with("fr") {
        Texts {
            title: "Mise à jour disponible",
            body: "La version {version} de chAthena est disponible. L'installer maintenant ? L'app redémarrera.",
            install: "Installer",
            later: "Plus tard",
            failed: "La mise à jour n'a pas pu être installée. Elle sera proposée à nouveau au prochain lancement.",
        }
    } else if locale.starts_with("nl") {
        Texts {
            title: "Update beschikbaar",
            body: "Versie {version} van chAthena is beschikbaar. Nu installeren? De app start opnieuw.",
            install: "Installeren",
            later: "Later",
            failed: "De update kon niet worden geïnstalleerd. Hij wordt bij de volgende start opnieuw aangeboden.",
        }
    } else {
        Texts {
            title: "Update available",
            body: "chAthena {version} is available. Install it now? The app will restart.",
            install: "Install",
            later: "Later",
            failed:
                "The update could not be installed. It will be offered again at the next launch.",
        }
    }
}

/// The manifest a debug build checks, only when `CHATHENA_DESKTOP_UPDATE_URL`
/// names one (a debug build accepts plain http, for a local file server). Without it a debug
/// build never checks: it shows a local server and is never replaced.
#[cfg(debug_assertions)]
fn debug_manifest() -> Option<Url> {
    std::env::var("CHATHENA_DESKTOP_UPDATE_URL")
        .ok()
        .and_then(|u| Url::parse(&u).ok())
}

fn updater(app: &AppHandle) -> tauri_plugin_updater::Result<tauri_plugin_updater::Updater> {
    #[cfg(debug_assertions)]
    if let Some(url) = debug_manifest() {
        return app.updater_builder().endpoints(vec![url])?.build();
    }
    app.updater()
}

/// Starts the checks in the background, for the life of the app.
pub fn watch(app: AppHandle) {
    #[cfg(debug_assertions)]
    if debug_manifest().is_none() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let mut put_off: Option<String> = None;
        loop {
            if let Err(e) = offer(&app, &mut put_off).await {
                eprintln!("update check failed: {e}");
            }
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

async fn offer(app: &AppHandle, put_off: &mut Option<String>) -> tauri_plugin_updater::Result<()> {
    let Some(update) = updater(app)?.check().await? else {
        return Ok(());
    };
    if put_off.as_deref() == Some(update.version.as_str()) {
        return Ok(());
    }

    let t = texts();
    let dialog = app.dialog().clone();
    let body = t.body.replace("{version}", &update.version);
    let (install, later) = (t.install.to_string(), t.later.to_string());
    let title = t.title;
    let yes = tauri::async_runtime::spawn_blocking(move || {
        dialog
            .message(body)
            .title(title)
            .kind(MessageDialogKind::Info)
            .buttons(MessageDialogButtons::OkCancelCustom(install, later))
            .blocking_show()
    })
    .await
    .unwrap_or(false);

    if !yes {
        *put_off = Some(update.version.clone());
        return Ok(());
    }

    if let Err(e) = update.download_and_install(|_, _| {}, || {}).await {
        *put_off = Some(update.version.clone());
        app.dialog()
            .message(t.failed)
            .title(t.title)
            .kind(MessageDialogKind::Warning)
            .show(|_| {});
        return Err(e);
    }
    app.restart();
}
