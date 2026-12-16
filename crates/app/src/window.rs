//! What the application's own window can ask for.

use std::path::Path;
use std::process::Stdio;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

use crate::settings::{Settings, Shared};

/// The switches shown in the window. The access to the price service is not part of them.
#[derive(Debug, Clone, Serialize)]
pub struct Switches {
    overlay_market: bool,
    overlay_forge: bool,
    share_market: bool,
    share_forge: bool,
    share_background: bool,
    share_fights: bool,
    follow_trade: bool,
    follow_forge: bool,
    follow_profit: bool,
    follow_log: bool,
    autostart: bool,
    auto_update: bool,
    /// The player has been shown what starts with Windows (see `Settings::introduced`).
    introduced: bool,
    /// The first-launch setup is still to be gone through (see `Settings::welcoming`).
    welcoming: bool,
    /// The settings could not be read back: the setup is gone through again, and says why.
    unread: bool,
    version: &'static str,
}

impl From<Settings> for Switches {
    fn from(settings: Settings) -> Self {
        Self {
            overlay_market: settings.overlay_market,
            overlay_forge: settings.overlay_forge,
            share_market: settings.share_market,
            share_forge: settings.share_forge,
            share_background: settings.share_background,
            share_fights: settings.share_fights,
            follow_trade: settings.follow_trade,
            follow_forge: settings.follow_forge,
            follow_profit: settings.follow_profit,
            follow_log: settings.follow_log,
            autostart: settings.autostart,
            auto_update: settings.auto_update,
            introduced: settings.introduced,
            welcoming: settings.welcoming,
            unread: settings.unread,
            version: env!("CARGO_PKG_VERSION"),
        }
    }
}

#[tauri::command]
pub fn switches(settings: State<Shared>) -> Switches {
    settings.get().into()
}

#[tauri::command]
pub fn switch(name: String, on: bool, settings: State<Shared>, fights: State<crate::fights::Fights>, app: AppHandle) -> Switches {
    let chosen = settings.switch(&name, on);
    // Fights switched off: what was recorded and what was waiting to leave is forgotten now.
    if name == "share_fights" && !on {
        fights.forget();
    }
    // Until the player has been through the introduction the switch is only a choice: what
    // Windows starts is set when they leave it (see `introduced`).
    if name == "autostart" && chosen.introduced {
        start_with_windows(chosen.autostart);
    }
    let switches: Switches = chosen.into();
    let _ = app.emit("switches", &switches);
    switches
}

/// The player has read what the reader is and what starts with Windows, and moved on (by
/// installing the reader or by putting it off): Windows' list now follows their choice.
#[tauri::command]
pub fn introduced(settings: State<Shared>) -> Switches {
    let chosen = settings.introduce();
    start_with_windows(chosen.autostart);
    chosen.into()
}

/// The player has ended the first-launch setup, or skipped it: what is switched on applies
/// from now on, and so does what starts with Windows.
#[tauri::command]
pub fn welcomed(settings: State<Shared>, app: AppHandle) -> Switches {
    let chosen = settings.welcomed();
    start_with_windows(chosen.autostart);
    // The icon near the clock no longer says the setup is to be ended.
    crate::republish(&app);
    let switches: Switches = chosen.into();
    let _ = app.emit("switches", &switches);
    switches
}

/// The program of the capture service, shipped in a folder beside the application. Asked to
/// install the service, it copies itself to a folder only an administrator can write to and
/// registers that copy: nothing of what is shipped here keeps running.
const SERVICE_PROGRAM: &str = r"service\dcp-reader-service.exe";

/// Installs or removes the capture service. Windows asks the player for permission: it is the
/// only part of the product that needs it, and only at this moment. Nothing calls this but a
/// button the player presses, after the window has said what the service is. The service is
/// given the words Windows shows under its name, in the player's language.
#[tauri::command]
pub fn capture_service(install: bool) -> bool {
    let Some(service) = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(SERVICE_PROGRAM))) else {
        return false;
    };
    let arguments = if install { format!("install \"{}\"", described()) } else { "uninstall".to_owned() };
    service.exists() && run(&service, PCWSTR(HSTRING::from(arguments).as_ptr()), w!("runas"), false)
}

/// What Windows shows under the capture service's name, as one argument: no quotation mark of
/// its own, and nothing that is not a plain character.
fn described() -> String {
    crate::i18n::text("service.description").chars().filter(|c| *c != '"' && *c != '\\' && !c.is_control()).collect()
}

/// Opens the plain-text journal of what was sent: the file being written, or the one before
/// it when there is one.
#[tauri::command]
pub fn open_journal(earlier: Option<bool>, journal: State<crate::journal::Journal>) -> bool {
    let file = if earlier == Some(true) { journal.earlier_file() } else { journal.file() };
    file.is_some_and(|file| run(&file, PCWSTR::null(), w!("open"), true))
}

/// Whether the journal has a file from before the one being written.
#[tauri::command]
pub fn journal_files(journal: State<crate::journal::Journal>) -> bool {
    journal.earlier_file().is_some()
}

/// Where the source code is published.
pub const SOURCE: &str = "https://github.com/dofus-community-project/dcp";

/// Tells the window where the source code is, or opens that page in the browser.
#[tauri::command]
pub fn source(open: bool) -> &'static str {
    use std::os::windows::process::CommandExt;
    if open {
        let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", SOURCE]).creation_flags(0x0800_0000).spawn();
    }
    SOURCE
}

/// Name of the application's entry among the programs Windows starts with the session, and
/// the name earlier releases gave it.
const STARTUP_ENTRY: &str = "DCP";
const EARLIER_STARTUP_ENTRY: &str = "PlayerTool";
const STARTUP_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// Argument that starts the application without opening its window.
pub const BACKGROUND: &str = "--background";

/// Adds the application to what Windows starts with the session, or removes it. This is the
/// current user's own list: no permission is needed.
pub fn start_with_windows(on: bool) {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    // A trial copy that records a visit is not the application the player installed: the
    // entry stays the installed one's.
    if crate::debug::recording() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    // An entry left under the earlier name would start the application a second time.
    let _ = std::process::Command::new("reg").args(["delete", STARTUP_KEY, "/v", EARLIER_STARTUP_ENTRY, "/f"]).creation_flags(NO_WINDOW).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let mut command = std::process::Command::new("reg");
    if on {
        let line = format!("\"{}\" {BACKGROUND}", exe.display());
        command.args(["add", STARTUP_KEY, "/v", STARTUP_ENTRY, "/t", "REG_SZ", "/d", &line, "/f"]);
    } else {
        command.args(["delete", STARTUP_KEY, "/v", STARTUP_ENTRY, "/f"]);
    }
    let _ = command.creation_flags(NO_WINDOW).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

fn run(target: &Path, arguments: PCWSTR, verb: PCWSTR, visible: bool) -> bool {
    let target = HSTRING::from(target.as_os_str());
    let show = if visible { SW_SHOWNORMAL } else { SW_HIDE };
    // Above 32 means the request was accepted.
    unsafe { ShellExecuteW(HWND::default(), verb, &target, arguments, PCWSTR::null(), show) }.0 as usize > 32
}
