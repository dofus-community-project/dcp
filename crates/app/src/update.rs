//! Newer versions of the application.
//!
//! The application looks, now and then, at the releases published with its source code. When
//! one is newer the window says so, quietly; nothing is downloaded and nothing restarts until
//! the player asks. What is downloaded is the installer of that release, accepted only if it
//! carries the signature that goes with the public key in `tauri.conf.json`.
//!
//! Looking fails silently: no release yet, no network, an answer that makes no sense. The
//! window then says nothing, and the application looks again later.
//!
//! The capture service is not replaced by an update: it runs from its own copy, installed
//! with the player's permission. Should a release need a newer service, the application
//! finds the service it reaches out of date once restarted, and the window asks for that
//! permission again.

use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::UpdaterExt;

/// How long after the start the first look is taken, and how often after that.
const FIRST_LOOK: Duration = Duration::from_secs(20);
const LOOK_EVERY: Duration = Duration::from_secs(6 * 3600);

/// The newer version found, if any, for a window that opens after it was announced.
#[derive(Default)]
pub struct Found(Mutex<Option<String>>);

/// Looks for a newer version for as long as the application runs.
pub fn watch(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        rest(FIRST_LOOK).await;
        loop {
            let newer = look(&app).await;
            let changed = {
                let state = app.state::<Found>();
                let mut found = state.0.lock().expect("found version");
                std::mem::replace(&mut *found, newer.clone()) != newer
            };
            if changed {
                let _ = app.emit_to("main", "update", &newer);
                crate::debug::note("update", &newer);
            }
            rest(LOOK_EVERY).await;
        }
    });
}

/// Waits without holding a thread of the runtime.
async fn rest(time: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(time)).await;
}

/// The version of the latest release, when it is newer than this one.
async fn look(app: &AppHandle) -> Option<String> {
    let update = app.updater().ok()?.check().await.ok()??;
    Some(update.version)
}

/// The newer version found, if any.
#[tauri::command]
pub fn update(found: State<Found>) -> Option<String> {
    found.0.lock().expect("found version").clone()
}

/// Downloads the newer version, checks its signature and installs it: the application closes,
/// the installer runs without a question, and the application starts again. Only ever called
/// by the button the player presses. False when it could not be done; nothing has changed then.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> bool {
    let Ok(updater) = app.updater() else {
        return false;
    };
    let Ok(Some(update)) = updater.check().await else {
        return false;
    };
    if update.download_and_install(|_, _| {}, || {}).await.is_err() {
        return false;
    }
    app.restart()
}
