//! Newer versions of the application.
//!
//! The application looks, at its start and then every hour, at the releases published with
//! its source code, and asks the site which version is the oldest it still takes.
//!
//! - A newer version is installed by itself when the player is not playing (the switch
//!   "Mises à jour automatiques" is on unless they turned it off): the application closes, the
//!   installer runs without a question, the application starts again. One try per version:
//!   should it fail, the window says so and offers a button.
//! - While the player plays, nothing restarts: the window says in plain sight that a version
//!   waits, and installs it when asked or at the next start.
//! - A version the site no longer takes must be left: the window comes to the front and shows
//!   nothing else until the update is installed. What such a version shares is refused by the
//!   site, so staying on it earns nothing.
//!
//! What is downloaded is the installer of the release, accepted only if it carries the
//! signature that goes with the public key in `tauri.conf.json`.
//!
//! Looking fails silently: no release yet, no network, an answer that makes no sense. The
//! application then looks again later.
//!
//! The capture service is not replaced by an update: it runs from its own copy, installed
//! with the player's permission. Should a release need a newer service, the application
//! finds the service it reaches out of date once restarted, and the window asks for that
//! permission again.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::UpdaterExt;

/// How long after the start the first look is taken, and how often after that.
const FIRST_LOOK: Duration = Duration::from_secs(20);
const LOOK_EVERY: Duration = Duration::from_secs(3600);

/// What is known of newer versions, for the window.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Newer {
    /// The newer version found, if any.
    version: Option<String>,
    /// This version is older than the oldest the site still takes.
    required: bool,
}

#[derive(Default)]
pub struct Found(Mutex<Newer>);

/// A version as three numbers; anything else is the oldest there is.
fn numbers(version: &str) -> (u32, u32, u32) {
    let mut parts = version.trim().split('.').map(|part| part.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// Whether `this` version is older than the oldest the site takes.
fn retired(this: &str, minimum: &str) -> bool {
    numbers(this) < numbers(minimum)
}

/// The oldest version the site still takes, as it says it. Asked without saying who asks.
fn minimum(base: &str) -> Option<String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).user_agent(crate::AGENT).build();
    let text = agent.get(&format!("{}/v1/software", base.trim_end_matches('/'))).call().ok()?.into_string().ok()?;
    serde_json::from_str::<serde_json::Value>(&text).ok()?["minimum"].as_str().map(str::to_owned)
}

/// Looks for a newer version for as long as the application runs.
pub fn watch(app: AppHandle, settings: crate::settings::Shared) {
    tauri::async_runtime::spawn(async move {
        rest(FIRST_LOOK).await;
        loop {
            let version = look(&app).await;
            let base = settings.get().address().to_owned();
            let asked = tauri::async_runtime::spawn_blocking(move || minimum(&base)).await.ok().flatten();
            let newer = Newer { required: asked.is_some_and(|minimum| retired(env!("CARGO_PKG_VERSION"), &minimum)), version };
            let changed = {
                let state = app.state::<Found>();
                let mut found = state.0.lock().expect("found version");
                std::mem::replace(&mut *found, newer.clone()) != newer
            };
            if changed {
                let _ = app.emit_to("main", "update", &newer);
                crate::debug::note("update", &newer);
                // A version that must be left is said in front of everything else.
                if newer.required {
                    if let Some(main) = app.get_webview_window("main") {
                        let _ = main.show();
                        let _ = main.unminimize();
                        let _ = main.set_focus();
                    }
                }
            }
            // Installed by itself when nothing is being played, once per version.
            if let Some(version) = newer.version.clone() {
                let chosen = settings.get();
                if chosen.auto_update && chosen.update_tried != version && !crate::playing(&app) {
                    settings.tried_update(&version);
                    let _ = app.emit_to("main", "updating", &version);
                    install(&app).await;
                }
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

/// What is known of newer versions.
#[tauri::command]
pub fn update(found: State<Found>) -> Newer {
    found.0.lock().expect("found version").clone()
}

/// Downloads the newer version, checks its signature and installs it: the application closes,
/// the installer runs without a question, and the application starts again. False when it
/// could not be done; nothing has changed then.
async fn install(app: &AppHandle) -> bool {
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

/// The same, when the player presses the button.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> bool {
    install(&app).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_retired_when_it_is_older_than_the_oldest_taken() {
        assert!(retired("0.1.2", "0.2.0"));
        assert!(retired("0.9.9", "0.10.0"));
        assert!(!retired("0.2.0", "0.2.0"));
        assert!(!retired("1.0.0", "0.2.0"));
        // Nothing is retired until the site says so, and an answer that makes no sense retires nothing.
        assert!(!retired("0.1.2", "0.0.0"));
        assert!(!retired("0.1.2", "bientôt"));
    }
}
