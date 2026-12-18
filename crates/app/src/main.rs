//! The application.
//!
//! One transparent window is laid over the game for as long as the game is the window the
//! player is using; it disappears the instant they switch to something else. The game's own
//! windows are found on screen so that each overlay follows the window it belongs to, and
//! the game's messages arrive from the capture service.
//!
//!   app [seconds]    optional: quit after that long (for trials)
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod background;
mod contribute;
mod debug;
mod desktop;
mod fights;
mod game;
mod history;
mod i18n;
mod journal;
mod lexend;
mod list;
mod market;
mod marks;
mod owners;
mod personal;
mod presence;
mod selling;
mod servers;
mod service;
mod settings;
mod shapes;
mod steady;
mod tally;
mod update;
mod window;
mod workshop;
mod writing;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use list::{List, ListMarks, Spot};
use locator::{expected_scale, find, find_near, GameWindow, Screen};
use protocol::{Definitions, Direction, Recognised, BUNDLED};
use reader::channel::{connect, read_record};
use reader::wire::typed_payload;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Position, Size, WebviewWindow, WindowEvent};
use windows::Win32::Foundation::HWND;

/// How the application names itself to the site: its version, so that one the site no longer
/// takes can be told to update (see `update`).
pub const AGENT: &str = concat!("DCP/", env!("CARGO_PKG_VERSION"));

/// Whether a game is open: an update does not restart the application while one is.
pub fn playing(app: &AppHandle) -> bool {
    app.state::<presence::Now>().get().open
}
use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE};

/// How often the game's presence is checked: the overlay must vanish at once.
const PRESENCE: Duration = Duration::from_millis(30);
/// How often the game's windows are looked for.
const LOOK: Duration = Duration::from_millis(250);
/// How often the overlay is told where the mouse is, while it rests over one of its bars.
const HOVER: Duration = Duration::from_millis(120);
/// How often reading figures are sent to the overlay.
const REPORT: Duration = Duration::from_millis(400);
/// How often readings kept aside are checked against the servers known by then.
const RELEASE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, PartialEq)]
struct Placed {
    kind: &'static str,
    x: i32,
    y: i32,
    width: u32,
    scale: f32,
}

#[derive(Debug, Clone, Default, Serialize)]
struct Reading {
    /// The capture service has been tried: until then nothing is known of it.
    known: bool,
    /// The capture service answers.
    connected: bool,
    /// The capture service on this machine is from another release and must be reinstalled.
    outdated: bool,
    /// A game is on a server, as Windows says at this moment (see `presence`): what is said of
    /// the game is never drawn from the last message heard.
    playing: bool,
    /// A game is open, on a server or not (at its login screen).
    open: bool,
    /// Name of the game server of the game in front, once recognised.
    server: Option<String>,
    /// Names of the servers of every game on one now: several can be open at once.
    servers: Vec<String>,
    /// An account is signed in on this machine: without one there are no points to show.
    signed: bool,
    /// The first-launch setup is not over: whatever the game does, nothing is listened to.
    welcoming: bool,
    /// Points earned by sharing, ever: the account's own count, or this machine's (see
    /// `tally`) without an account. Not known while an account is signed in and the service
    /// has not said yet what it holds: this machine's count is not the account's.
    shared: Option<f64>,
    /// Items whose prices of the moment the account can still open on the site, as the
    /// service counts them. Unknown without an account.
    access: Option<u64>,
}

/// What the icon in the notification area says when hovered.
fn tooltip(reading: &Reading) -> &'static str {
    match (reading.connected, reading.outdated, reading.playing) {
        _ if reading.welcoming => i18n::text("tray.welcoming"),
        _ if !reading.known => "DCP",
        (false, true, _) => i18n::text("tray.outdated"),
        (false, false, _) => i18n::text("tray.unallowed"),
        (true, _, true) => i18n::text("tray.playing"),
        (true, _, false) if reading.open => i18n::text("tray.idle"),
        (true, _, false) => i18n::text("tray.waiting"),
    }
}

/// The menu of the icon in the notification area, kept to be reworded.
struct TrayMenu {
    open: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

/// The language has just changed: what the application says outside its windows says it again,
/// in the new one (the windows start again by themselves).
pub(crate) fn reword(app: &AppHandle) {
    if let Some(menu) = app.try_state::<TrayMenu>() {
        let _ = menu.open.set_text(i18n::text("tray.open"));
        let _ = menu.quit.set_text(i18n::text("tray.quit"));
    }
    let latest = app.state::<Latest>().0.lock().expect("latest reading").clone();
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_tooltip(Some(tooltip(&Reading { welcoming: app.state::<settings::Shared>().get().welcoming, ..latest })));
    }
}

/// Identifier of the icon in the notification area.
const TRAY: &str = "tray";

/// How often the account's summary is asked for while the window is on screen, and while it
/// is not. One small request each time: often enough for an access closed from the site to
/// show within the minute when the player is looking, rarely enough to weigh nothing.
const ACCOUNT_SEEN: Duration = Duration::from_secs(60);
const ACCOUNT_UNSEEN: Duration = Duration::from_secs(300);

/// Raised when the window has just been shown or has come to the front: the account is
/// asked about at once.
#[derive(Default)]
struct Attention(Arc<std::sync::atomic::AtomicBool>);

/// The latest state of the reading, for a window that opens after it was announced.
#[derive(Default)]
struct Latest(Mutex<Reading>);

/// What sharing has earned, as last counted: by this machine, or by the service once the
/// player has an account. It changes when the service answers, whatever the game is doing.
struct Counted {
    /// Tenths of a point.
    tenths: AtomicU64,
    /// What the account can still open on the site; `UNKNOWN` without an account.
    access: AtomicU64,
    /// The count is the one the service holds for the account, not this machine's own.
    of_account: std::sync::atomic::AtomicBool,
}

/// The points to show. Signed in, only the account's own count is: this machine's count is
/// another number, and showing it until the service answers would make the account's count
/// look like points just earned when it takes its place.
fn points_shown(signed: bool, of_account: bool, tenths: u64) -> Option<f64> {
    (of_account || !signed).then_some(tenths as f64 / 10.0)
}

const UNKNOWN: u64 = u64::MAX;

impl Default for Counted {
    fn default() -> Self {
        Self { tenths: AtomicU64::new(0), access: AtomicU64::new(UNKNOWN), of_account: std::sync::atomic::AtomicBool::new(false) }
    }
}

/// Tells the windows the state of the reading, with the latest counts and where the games
/// stand, when any of it changed.
fn publish(app: &AppHandle, reading: &Reading) {
    let counted = app.state::<Counted>();
    let signed = !app.state::<settings::Shared>().get().token.is_empty();
    let welcoming = app.state::<settings::Shared>().get().welcoming;
    {
        let state = app.state::<Latest>();
        let mut latest = state.0.lock().expect("latest reading");
        // Where the games stand is read under the lock: whoever publishes last tells the latest.
        let game = app.state::<presence::Now>().get();
        let reading = Reading {
            shared: points_shown(signed, counted.of_account.load(Ordering::Relaxed), counted.tenths.load(Ordering::Relaxed)),
            access: Some(counted.access.load(Ordering::Relaxed)).filter(|left| *left != UNKNOWN),
            signed,
            welcoming,
            playing: game.playing,
            open: game.open,
            // The game in front is only named while its server is one of those played on.
            server: reading.server.clone().filter(|name| game.servers.contains(name)),
            servers: game.servers,
            ..reading.clone()
        };
        if serde_json::to_string(&*latest).ok() == serde_json::to_string(&reading).ok() {
            return;
        }
        *latest = reading;
    }
    // What is told is what stands now, not what this call brought: another call may have
    // changed it in between, and the windows must be left with the latest.
    let reading = app.state::<Latest>().0.lock().expect("latest reading").clone();
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_tooltip(Some(tooltip(&reading)));
    }
    debug::tell(app, "reading", &reading);
}

/// Tells the windows where things stand again, when what changed is not the reading itself:
/// the first-launch setup has just ended.
pub(crate) fn republish(app: &AppHandle) {
    let latest = app.state::<Latest>().0.lock().expect("latest reading").clone();
    if latest.known {
        publish(app, &latest);
    } else if let Some(tray) = app.tray_by_id(TRAY) {
        // Nothing is known of the listening yet: the icon alone is put right.
        let _ = tray.set_tooltip(Some(tooltip(&Reading { welcoming: app.state::<settings::Shared>().get().welcoming, ..latest })));
    }
}

#[tauri::command]
fn reading(latest: tauri::State<Latest>) -> Reading {
    latest.0.lock().expect("latest reading").clone()
}

fn kind(window: GameWindow) -> &'static str {
    match window {
        GameWindow::Market => "market",
        GameWindow::Forge => "forge",
        GameWindow::Crusher => "crusher",
        GameWindow::Recipes => "recipes",
    }
}

fn main() {
    let seconds: Option<u64> = std::env::args().skip(1).find_map(|a| a.parse().ok());
    let in_background = std::env::args().any(|argument| argument == window::BACKGROUND);
    debug::check_desktop();
    let chosen = settings::Shared::load(settings::folder().map(|folder| folder.join("settings.json")));
    i18n::choose(&chosen.get().language);
    let (for_overlays, for_reading) = (chosen.clone(), chosen.clone());
    let marks = marks::Marks::default();
    marks.remember(settings::folder().map(|folder| folder.join("icons-learnt.json")));
    marks.remember_writing(settings::folder().map(|folder| folder.join("writing-learnt.json")));
    let sent = journal::Journal::open(settings::folder().map(|folder| folder.join("shared.log")), marks.clone());
    let (sent_for_window, sent_for_reading) = (sent.clone(), sent);
    // The player's fights: what waits to be sent is found again from one run to the next.
    let fought = fights::Fights::open(settings::folder().map(|folder| folder.join("fights")));
    let (fought_for_reading, fought_for_update, fought_for_window) = (fought.clone(), fought.clone(), fought);
    let (marks_for_screen, marks_for_reading) = (marks.clone(), marks);
    // Keeps Windows' list in step with the switch, also when the program has moved. Not before
    // the player has been shown that switch: a first run adds nothing to what Windows starts.
    if chosen.get().introduced {
        window::start_with_windows(chosen.get().autostart);
    }
    tauri::Builder::default()
        // One copy at a time: a second launch (a double click while the first sits in the
        // notification area) brings the running window forward and ends there.
        .plugin(tauri_plugin_single_instance::init(|app, _arguments, _folder| {
            if let Some(main) = app.get_webview_window("main") {
                let _ = main.unminimize();
                let _ = main.show();
                let _ = main.set_focus();
            }
        }))
        .manage(chosen)
        .manage(Latest::default())
        .manage(presence::Now::default())
        .manage(Counted::default())
        .manage(account::Pending::default())
        .manage(update::Found::default())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(sent_for_window)
        .manage(fought_for_window)
        .invoke_handler(tauri::generate_handler![reading, window::switches, window::switch, window::introduced, window::welcomed, window::capture_service, window::open_journal, window::journal_files, window::source, journal::journal, journal::today, i18n::texts, i18n::set_language, account::account, account::sign_in, account::cancel_sign_in, account::sign_out, account::reopen_page, update::update, update::install_update])
        // Closing the window does not stop anything: the application stays in the notification area.
        .manage(Attention::default())
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                // Shown again, or back in front: the account is asked about now.
                WindowEvent::Focused(true) => window.state::<Attention>().0.store(true, Ordering::Relaxed),
                _ => {}
            }
        })
        .setup(move |app| {
            // An access the service refuses signs this machine out: the window is told as
            // for any change of the account, and the overlay with the next state of the reading.
            let (handle, held) = (app.handle().clone(), app.state::<settings::Shared>().inner().clone());
            let account = held.clone();
            held.on_expired(move || {
                let _ = handle.emit_to("main", "account", account::signed_in(&account));
                let latest = handle.state::<Latest>().0.lock().expect("latest reading").clone();
                if latest.known {
                    publish(&handle, &latest);
                }
            });
            let open = MenuItem::with_id(app, "open", i18n::text("tray.open"), true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", i18n::text("tray.quit"), true, None::<&str>)?;
            let show = |app: &AppHandle| {
                if let Some(main) = app.get_webview_window("main") {
                    let _ = main.show();
                    let _ = main.set_focus();
                }
            };
            TrayIconBuilder::with_id(TRAY)
                .icon(app.default_window_icon().expect("application icon").clone())
                .tooltip(tooltip(&Reading { welcoming: held.get().welcoming, ..Reading::default() }))
                .menu(&Menu::with_items(app, &[&open, &quit])?)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "open" => show(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(move |tray, event| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, .. } = event {
                        show(tray.app_handle());
                    }
                })
                .build(app)?;
            app.manage(TrayMenu { open, quit });
            if !in_background {
                show(app.handle());
            }
            let overlay = app.get_webview_window("overlay").expect("overlay window");
            overlay.set_ignore_cursor_events(true)?;
            if std::env::var_os("OVERLAY_IN_SCREENSHOTS").is_none() {
                // Keeps the overlay out of what the locator sees (and out of screenshots).
                let handle = HWND(overlay.hwnd()?.0 as _);
                let _ = unsafe { SetWindowDisplayAffinity(handle, WDA_EXCLUDEFROMCAPTURE) };
            }
            let handle = app.handle().clone();
            let interest = Arc::new(Interest::default());
            let noted = interest.clone();
            let front = Arc::new(Front::default());
            let in_front = front.clone();
            std::thread::spawn(move || follow_game(&handle, &overlay, &for_overlays, &marks_for_screen, &interest, &front));
            let handle = app.handle().clone();
            sent_for_reading.attach(handle.clone());
            std::thread::spawn(move || read_game(&handle, &for_reading, &marks_for_reading, &noted, &in_front, sent_for_reading, fought_for_reading));
            // A trial copy recording a visit never updates: what it would install is the player's.
            if !debug::recording() {
                update::watch(app.handle().clone(), app.state::<settings::Shared>().inner().clone(), fought_for_update);
            }
            if let Some(seconds) = seconds {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(seconds));
                    handle.exit(0);
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to start");
}

/// How long a change of the screen is waited for before the rest of the beat goes on.
const FRAME_WAIT: Duration = Duration::from_millis(12);
/// The game the player is in, or was last in, when several are open: the program its window
/// belongs to (0 before any was seen), and how many times that has changed. The overlay only
/// ever shows what the server said to that game.
#[derive(Default)]
struct Front {
    program: std::sync::atomic::AtomicU32,
    turns: AtomicU64,
}

/// When the game last exchanged something about each of its windows. A window is only looked
/// for on screen while the game is talking about it: the rest of the time, which is most of
/// the time, the screen is not examined at all.
#[derive(Default)]
struct Interest {
    market: AtomicU64,
    forge: AtomicU64,
}

/// How long after the last exchange a window is still looked for.
const INTEREST: Duration = Duration::from_secs(300);

impl Interest {
    fn now() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
    }

    /// The game has just said something that belongs to a window.
    fn note(&self, message: &str) {
        let window = match message {
            "market_request" | "item_offers" | "category_items" | "sales_history" | "inventory" | "own_listings" | "listing_added" | "listing_changed" => &self.market,
            "workshop_placed" | "forge_result" => &self.forge,
            _ => return,
        };
        window.store(Self::now(), Ordering::Relaxed);
    }

    /// Another game has come to the front: what was said to the previous one is not about it.
    fn forget(&self) {
        self.market.store(0, Ordering::Relaxed);
        self.forge.store(0, Ordering::Relaxed);
    }

    /// When the game last said anything that belongs to a window.
    fn latest(&self) -> u64 {
        self.market.load(Ordering::Relaxed).max(self.forge.load(Ordering::Relaxed))
    }

    fn recent(&self, window: GameWindow) -> bool {
        let last = match window {
            GameWindow::Market => self.market.load(Ordering::Relaxed),
            GameWindow::Forge => self.forge.load(Ordering::Relaxed),
            GameWindow::Crusher | GameWindow::Recipes => 0,
        };
        Self::now().saturating_sub(last) <= INTEREST.as_millis() as u64
    }
}

/// Shows the overlay over the game while the player is in it, tells it where the game's
/// windows are, and which rows of the marketplace's list to mark.
///
/// The screen is followed through `desktop`, which costs nothing while the picture stays the
/// same. The game's windows are looked for now and then on the whole picture; the list is read
/// on a thin strip of it each time the picture changes, so that its marks leave the instant it
/// moves and come back once it rests. Chasing a moving list would only make them stutter.
fn follow_game(app: &AppHandle, overlay: &WebviewWindow, chosen: &settings::Shared, marks: &marks::Marks, interest: &Interest, front: &Front) {
    let mut shown: Option<game::Area> = None;
    let mut title_scales: HashMap<(u32, u32, GameWindow), f32> = HashMap::new();
    let mut placed: Vec<Placed> = Vec::new();
    // Where each window was last found.
    let mut found: HashMap<GameWindow, locator::Located> = HashMap::new();
    let mut steady = steady::Steady::default();
    let mut looked = Instant::now() - LOOK;
    let mut checked = Instant::now();
    // Windows whose title is hidden for now, kept where they were.
    let mut hidden: HashMap<GameWindow, locator::Located> = HashMap::new();
    let mut changed_since_look = true;
    let mut screen_copy: Option<desktop::Desktop> = None;
    let mut list = List::new(Instant::now());
    let mut load = debug::Load::default();
    let mut history: Option<Spot> = None;
    let mut pointer = list::Pointer::default();
    let mut recorded_mouse: Option<i32> = None;
    // Looks that found nothing since the game last spoke of a window: the player has probably
    // closed it, so it is looked for less often.
    let (mut misses, mut spoken) = (0u32, 0u64);
    // Whether the picture kept last holds the whole screen, and the band the price history
    // button is looked for in.
    let (mut have_whole, mut have_history) = (false, false);
    let (mut list_read, mut list_stale) = (Instant::now(), false);
    // Where the mouse is over one of the overlay's bars, as last told. The overlay lets the
    // mouse through to the game, so it cannot know by itself what is being pointed at.
    let (mut hover, mut hover_checked): (Option<(i32, i32)>, Instant) = (None, Instant::now());
    loop {
        load.report(app);
        let active = game::active_game();
        let area = active.map(|(_, area)| area);
        if let Some((program, _)) = active {
            let before = front.program.swap(program, Ordering::Relaxed);
            if before != 0 && before != program {
                // Another game than the one the overlay was showing things about. Everything
                // shown goes at once; it comes back when the server speaks to this one.
                front.turns.fetch_add(1, Ordering::Relaxed);
                interest.forget();
                marks.forget();
                found.clear();
                hidden.clear();
                placed.clear();
                history = None;
                let _ = app.emit_to("overlay", "front", ());
            }
        }
        if area != shown {
            match area {
                Some(area) => {
                    let _ = overlay.set_position(Position::Physical(PhysicalPosition { x: area.x, y: area.y }));
                    let _ = overlay.set_size(Size::Physical(PhysicalSize { width: area.width, height: area.height }));
                    let _ = overlay.show();
                }
                None => {
                    let _ = overlay.hide();
                }
            }
            shown = area;
            steady.reset();
            found.clear();
            changed_since_look = true;
        }
        let Some(area) = area else {
            tell_list(app, marks, &mut list, ListMarks::default());
            std::thread::sleep(PRESENCE);
            continue;
        };
        if hover_checked.elapsed() >= HOVER {
            hover_checked = Instant::now();
            // A bar sits right above its window, one to three rows high (see `fit` in the overlay).
            let over = |(x, y): &(i32, i32)| placed.iter().any(|bar| (bar.x..bar.x + bar.width as i32).contains(x) && (bar.y - (165.0 * bar.scale) as i32..bar.y).contains(y));
            let now = game::mouse_in(area).filter(over);
            if now != hover {
                hover = now;
                let _ = app.emit_to("overlay", "hover", hover);
            }
        }
        // Which windows are worth looking for: switched on by the player, and talked about
        // by the game lately.
        let settings = chosen.get();
        let wanted: Vec<GameWindow> = [GameWindow::Market, GameWindow::Forge]
            .into_iter()
            .filter(|window| match window {
                GameWindow::Market => settings.overlay_market,
                GameWindow::Forge => settings.overlay_forge,
                GameWindow::Crusher | GameWindow::Recipes => false, // no overlay yet
            })
            .filter(|window| interest.recent(*window))
            .collect();
        if wanted.is_empty() {
            // Nothing to show: the screen is not even followed.
            found.clear();
            hidden.clear();
            if !placed.is_empty() {
                placed.clear();
                debug::tell(app, "layout", &placed);
            }
            tell_list(app, marks, &mut list, ListMarks::default());
            std::thread::sleep(PRESENCE);
            continue;
        }
        // Has the picture changed? Without the desktop copy (remote session, old driver) the
        // screen is photographed the slow way, less often, and always taken as changed.
        if screen_copy.is_none() {
            screen_copy = desktop::Desktop::following(area.x + area.width as i32 / 2, area.y + area.height as i32 / 2);
        }
        let began = Instant::now();
        // Only what will be read is kept of each new picture, unless a window has to be
        // looked for on the whole of it.
        let whole = wanted.iter().any(|window| !found.contains_key(window));
        let mut parts: Vec<game::Area> = Vec::new();
        let mut with_history = whole;
        if !whole {
            parts.extend(found.values().map(|at| title_band(area, at)));
            if let Some(market) = found.get(&GameWindow::Market) {
                parts.push(list_strip(area, market));
                parts.extend(list_edge(area, market));
                // What the rows write is read on this column: it must be as fresh as the strip,
                // not left from an older picture.
                parts.push(list_text(area, market));
                if marks.history_wanted() {
                    parts.extend(history_sides(area, market));
                    with_history = true;
                }
            }
        }
        let refreshed = screen_copy.as_mut().map(|copy| copy.refresh(FRAME_WAIT, &parts));
        load.refresh += began.elapsed();
        let changed = match refreshed {
            Some(Some(changed)) => changed,
            Some(None) => {
                screen_copy = None; // lost (resolution change, locked session…): asked for again
                std::thread::sleep(PRESENCE);
                continue;
            }
            None => {
                std::thread::sleep(PRESENCE);
                true
            }
        };
        changed_since_look |= changed;
        if changed || screen_copy.is_none() {
            (have_whole, have_history) = (whole || screen_copy.is_none(), with_history || screen_copy.is_none());
        }
        load.frames += changed as u32;
        let mut read = |part: game::Area| match screen_copy.as_mut() {
            Some(copy) => copy.read(part),
            None => game::picture(part),
        };

        found.retain(|window, _| wanted.contains(window));

        // A window already found is checked on the band that holds its title: a few thousand
        // pixels. Only when it is not where it was is the whole picture examined again.
        if changed && checked.elapsed() >= CHECK {
            checked = Instant::now();
            let began = Instant::now();
            let checked: Vec<(GameWindow, Option<locator::Located>)> = found.iter().map(|(window, at)| (*window, still_there(area, *window, at, &mut read))).collect();
            for (window, again) in checked {
                match again {
                    // Where it was; what shows of it may have changed (a window moved over it).
                    Some(again) => {
                        if let Some(at) = found.get_mut(&window) {
                            at.shown = again.shown;
                        }
                    }
                    None => {
                        found.remove(&window);
                    }
                }
            }
            load.check += began.elapsed();
        }
        let missing = wanted.iter().any(|window| !found.contains_key(window));
        if std::mem::replace(&mut spoken, interest.latest()) != spoken {
            misses = 0;
        }
        if missing && have_whole && changed_since_look && looked.elapsed() >= if misses < 8 { LOOK } else { LOOK * 6 } {
            looked = Instant::now();
            changed_since_look = false;
            let began = Instant::now();
            load.looks += 1;
            if let Some(pixels) = read(area) {
                // A trial recording keeps now and then what a look that misses a window saw.
                if misses % 4 == 0 {
                    debug::picture("whole", 0, 0, area.width, area.height, &pixels);
                }
                let screen = Screen::new(&pixels, area.width as usize, area.height as usize, 4);
                for window in wanted.iter().copied().filter(|window| !found.contains_key(window)).collect::<Vec<_>>() {
                    let key = (area.width, area.height, window);
                    let located = match title_scales.get(&key) {
                        Some(&scale) => find(&screen, window, scale),
                        None => find_near(&screen, window, expected_scale(area.width, area.height)),
                    };
                    if let Some(located) = located {
                        title_scales.insert(key, located.title_scale);
                    }
                    // A window whose title is hidden for a moment keeps its place (see `steady`),
                    // but is not counted as found: it is looked for again at the next look.
                    match (located, steady.settle(&screen, window, located)) {
                        (Some(_), Some(settled)) => {
                            found.insert(window, settled);
                        }
                        (None, Some(settled)) => {
                            hidden.insert(window, settled);
                        }
                        _ => {
                            hidden.remove(&window);
                        }
                    }
                }
            }
            load.look += began.elapsed();
            misses = if wanted.iter().any(|window| !found.contains_key(window)) { misses + 1 } else { 0 };
        }
        hidden.retain(|window, _| wanted.contains(window) && !found.contains_key(window));
        let mut now: Vec<Placed> = [GameWindow::Market, GameWindow::Forge]
            .into_iter()
            .filter_map(|window| found.get(&window).or_else(|| hidden.get(&window)))
            .map(|located| Placed { kind: kind(located.window), x: located.x, y: located.y, width: located.width, scale: located.scale })
            .collect();
        now.dedup();
        if now != placed {
            debug::tell(app, "layout", &now);
            placed = now;
        }
        let market = found.get(&GameWindow::Market).or_else(|| hidden.get(&GameWindow::Market)).copied();

        // The price history button of the open item, while reading it is waiting. It is looked
        // for beside the marketplace, then only checked where it was found.
        match (market, marks.history_item()) {
            (Some(market), Some(item)) => {
                // Only on a new picture: the same one would show the same. A button found is
                // checked on each new one, so that its ring leaves the moment something covers it.
                if changed && have_history && (history.is_some() || pointer.due(item, Instant::now())) {
                    let (began, checked) = (Instant::now(), history.is_some());
                    history = match history {
                        Some(spot) => {
                            let around = game::Area { x: area.x + spot.x - 6, y: area.y + spot.y - 6, width: spot.size as u32 + 12, height: spot.size as u32 + 12 };
                            read(around)
                                .inspect(|pixels| debug::picture("spot", around.x - area.x, around.y - area.y, around.width, around.height, pixels))
                                .and_then(|pixels| locator::history_button(&Screen::new(&pixels, around.width as usize, around.height as usize, 4), market.scale))
                                .filter(|(x, y)| (x - 6).abs() <= 2 && (y - 6).abs() <= 2)
                                .map(|_| spot)
                        }
                        // The panel opens beside the marketplace: the band is searched on
                        // either side of it, never on the marketplace itself.
                        None => history_sides(area, &market).into_iter().find_map(|side| {
                            let (left, top) = (side.x - area.x, side.y - area.y);
                            read(side)
                                .inspect(|pixels| debug::picture("band", left, top, side.width, side.height, pixels))
                                .and_then(|pixels| locator::history_button(&Screen::new(&pixels, side.width as usize, side.height as usize, 4), market.scale))
                                .map(|(x, y)| Spot { x: x + left, y: y + top, size: (locator::HISTORY_BUTTON * market.scale).round() as i32 })
                        }),
                    };
                    if pointer.looked(history.is_some(), Instant::now()) {
                        // Looked for long enough: this panel has no such button.
                        marks.history_absent(item);
                    }
                    if debug::recording() {
                        let ms = began.elapsed().as_secs_f64() * 1000.0;
                        let band = history_band(area, &market);
                        debug::note("history_look", &serde_json::json!({ "item": item, "checked": checked, "found": history, "ms": ms, "band": (band.y - area.y, band.height) }));
                    }
                }
            }
            _ => history = None,
        }
        let began = Instant::now();
        let now = match market {
            Some(market) => {
                list_stale |= changed;
                if list_stale && list_read.elapsed() >= LIST_EVERY {
                    list_stale = false;
                    list_read = Instant::now();
                    let strip = list_strip(area, &market);
                    // The edge, when it is in sight (the marketplace may stand partly out of it).
                    let edge = list_edge(area, &market).and_then(|edge| Some((edge, read(edge)?)));
                    // Nothing is worked out again while the strip and the edge stay the same.
                    if let Some(pixels) = read(strip) {
                        let edge_pixels = edge.as_ref().map(|(_, pixels)| pixels.clone()).unwrap_or_default();
                        if pixels != list.strip || edge_pixels != list.edge {
                            debug::picture("strip", strip.x - area.x, strip.y - area.y, strip.width, strip.height, &pixels);
                            let mut rows = list::rows(&pixels, (strip.x - area.x, strip.y - area.y, strip.width, strip.height), &market);
                            if let Some((edge, edge_pixels)) = &edge {
                                debug::picture("edge", edge.x - area.x, edge.y - area.y, edge.width, edge.height, edge_pixels);
                                list::edge(&mut rows, edge_pixels, (edge.x - area.x, edge.y - area.y, edge.width, edge.height), &market);
                            }
                            (list.strip, list.edge) = (pixels, edge_pixels);
                            list.seen(rows, Instant::now());
                        }
                    }
                    load.strip += list_read.elapsed();
                    load.strips += 1;
                }
                let mouse_y = game::mouse_in(area).map(|(_, y)| y);
                if debug::recording() && mouse_y != recorded_mouse {
                    recorded_mouse = mouse_y;
                    debug::note("mouse", &mouse_y);
                }
                // What the rows write, read in one go on the column of their names, levels and prices.
                let fresh = found.contains_key(&GameWindow::Market);
                let mut texts = |rows: &[locator::Row]| -> Vec<Option<locator::RowWriting>> {
                    let column = list_text(area, &market);
                    // Only the column kept fresh with each picture is read (see `parts`).
                    let Some(pixels) = read(column).filter(|_| fresh) else {
                        return vec![None; rows.len()];
                    };
                    debug::picture("rows", column.x - area.x, column.y - area.y, column.width, column.height, &pixels);
                    let screen = Screen::new(&pixels, column.width as usize, column.height as usize, 4);
                    let (left, top) = (column.x - area.x, column.y - area.y);
                    let row_left = market.x + (locator::ROW_LEFT * market.scale).round() as i32;
                    rows.iter().map(|row| locator::row_writing(&screen, row_left - left, row.top - top, market.scale)).collect()
                };
                let now = list::marks(&market, marks, &mut list, mouse_y, Instant::now(), &mut texts);
                if debug::on() {
                    list.tell_rows();
                }
                now
            }
            None => ListMarks::default(),
        };
        load.list += began.elapsed();
        let now = ListMarks { history, history_gain: marks.history_gain(), ..now };
        tell_list(app, marks, &mut list, now);
    }
}

/// The list is read again at most this often while the picture keeps changing.
const LIST_EVERY: Duration = Duration::from_millis(50);

/// How often a window already found is checked.
const CHECK: Duration = Duration::from_millis(100);

/// The band that holds a window's title, within the game: deep enough for the marketplace's
/// search field, which tells it when its right side is out of sight (see `locator`).
fn title_band(area: game::Area, at: &locator::Located) -> game::Area {
    let deep = if at.window == GameWindow::Market { 170.0 } else { 90.0 };
    let height = (deep * at.scale).round() as i32;
    let (left, top) = ((at.x - 4).max(0), (at.y - 4).max(0));
    let right = (at.x + at.width as i32 + 4).min(area.width as i32);
    let bottom = (at.y + height + 4).min(area.height as i32);
    game::Area { x: area.x + left, y: area.y + top, width: (right - left).max(1) as u32, height: (bottom - top).max(1) as u32 }
}

/// The strip of the marketplace's list that holds the icons of its rows.
fn list_strip(area: game::Area, market: &locator::Located) -> game::Area {
    let at = |offset: f32| (offset * market.scale).round() as i32;
    game::Area {
        x: area.x + market.x + at(locator::ROW_LEFT) - 2,
        y: area.y + market.y + at(locator::LIST_TOP) - 2,
        width: at(84.0).max(16) as u32,
        height: (at(locator::LIST_BOTTOM - locator::LIST_TOP) + 5) as u32,
    }
}

/// A thin column of the marketplace's list right of the rows' prices, where the overlay writes
/// what a row earns: what lies over the rows there hides their marks (see `list::edge`).
fn list_edge(area: game::Area, market: &locator::Located) -> Option<game::Area> {
    let at = |offset: f32| (offset * market.scale).round() as i32;
    let x = market.x + at(locator::EDGE_COLUMN);
    let in_sight = market.shown.is_none_or(|(left, right)| (left..=right).contains(&x)) && x >= 1 && x + 2 <= area.width as i32;
    in_sight.then(|| game::Area { x: area.x + x - 1, width: 3, ..list_strip(area, market) })
}

/// The part of the marketplace's list where its rows write their names, levels and prices.
fn list_text(area: game::Area, market: &locator::Located) -> game::Area {
    let at = |offset: f32| (offset * market.scale).round() as i32;
    game::Area {
        x: area.x + market.x + at(locator::ROW_LEFT),
        y: area.y + market.y + at(locator::LIST_TOP),
        width: at(locator::ROW_WIDTH) as u32,
        height: at(locator::LIST_BOTTOM - locator::LIST_TOP) as u32,
    }
}

/// The band, across the game, where the open item's panel shows its price history button.
fn history_band(area: game::Area, market: &locator::Located) -> game::Area {
    let top = (market.y - (10.0 * market.scale) as i32).max(0);
    let height = ((330.0 * market.scale) as i32).min(area.height as i32 - top).max(1);
    game::Area { x: area.x, y: area.y + top, width: area.width, height: height as u32 }
}

/// The two parts of `history_band` on either side of the marketplace, within the game.
fn history_sides(area: game::Area, market: &locator::Located) -> Vec<game::Area> {
    let band = history_band(area, market);
    let (left, right) = (market.x.clamp(0, area.width as i32), (market.x + market.width as i32).clamp(0, area.width as i32));
    [(0, left), (right, area.width as i32)]
        .into_iter()
        .filter(|(from, to)| to - from >= (locator::HISTORY_BUTTON * market.scale) as i32 + 4)
        .map(|(from, to)| game::Area { x: area.x + from, width: (to - from) as u32, ..band })
        .collect()
}

/// Whether a window is still where it was found, judged on the band that holds its title.
/// Returns it as found again there, in pixels of the game's client area.
fn still_there(area: game::Area, window: GameWindow, at: &locator::Located, read: &mut impl FnMut(game::Area) -> Option<Vec<u8>>) -> Option<locator::Located> {
    let band = title_band(area, at);
    let pixels = read(band)?;
    let screen = Screen::new(&pixels, band.width as usize, band.height as usize, 4);
    let (left, top) = (band.x - area.x, band.y - area.y);
    find(&screen, window, at.title_scale)
        .filter(|again| (again.x + left - at.x).abs() <= 2 && (again.y + top - at.y).abs() <= 2 && again.width.abs_diff(at.width) <= 3)
        .map(|again| locator::Located { x: again.x + left, y: again.y + top, shown: again.shown.map(|(from, to)| (from + left, to + left)), ..again })
}

/// Tells the overlay what to show on the list, when that has changed.
fn tell_list(app: &AppHandle, marks: &marks::Marks, list: &mut List, mut now: ListMarks) {
    if let Some(item) = marks.take_earned() {
        now.earned = list.shown.marks.iter().filter(|mark| mark.items.contains(&item) && !now.marks.contains(mark)).cloned().collect();
    }
    if marks.take_history_earned() {
        now.history_earned = list.shown.history.filter(|_| now.history.is_none());
    }
    if now != list.shown {
        debug::tell(app, "marks", &now);
        list.shown = now;
    }
}

/// Where the game says an item is when it is neither worn nor in a shortcut.
const STORED: u64 = 63;

/// How long a connection that has said nothing still counts as open when Windows could not
/// be asked. A game that is open speaks far more often than this.
const LIVE: Duration = Duration::from_secs(120);
/// How often Windows is asked which connections are still there.
const SETTLE: Duration = Duration::from_secs(5);

/// Brings what is known of the game's connections in line with what Windows lists (`held`;
/// `None` when the list could not be read: nothing is concluded then). A connection that is
/// listed no more has ended. A game holds one connection to its server: when the program of
/// the connection that has just spoken (`current`) holds others, older, they are behind it,
/// whether or not Windows still lists them for a moment. Returns the connections let go.
fn settle(clients: &mut HashMap<(std::net::Ipv4Addr, u16), Client>, held: Option<&[owners::Held]>, current: (std::net::Ipv4Addr, u16), port: u16) -> Vec<Client> {
    let Some(held) = held else {
        return Vec::new();
    };
    let program_of = |key: &(std::net::Ipv4Addr, u16)| held.iter().find(|one| (one.remote, one.local_port, one.remote_port) == (key.0, key.1, port)).map(|one| one.program);
    for (key, client) in clients.iter_mut() {
        if let Some(program) = program_of(key) {
            // Listed: it is there, however long it has said nothing.
            (client.program, client.heard) = (Some(program), Instant::now());
        }
    }
    let mine = clients.get(&current).and_then(|client| client.program);
    let gone: Vec<_> = clients
        .iter()
        .filter(|(key, client)| {
            let ended = **key != current && program_of(key).is_none();
            let replaced = **key != current && mine.is_some() && client.program == mine;
            ended || replaced
        })
        .map(|(key, _)| *key)
        .collect();
    gone.into_iter().filter_map(|key| clients.remove(&key)).collect()
}

/// Whether what the server says on a connection may reach the overlay: the connection must
/// belong to the game in front. A connection whose program Windows did not tell is only
/// trusted when it is the only game there is.
fn shows(program: Option<u32>, in_front: u32, games: usize) -> bool {
    match program {
        Some(program) => program == in_front || (games == 1 && in_front == 0),
        None => games == 1,
    }
}


/// What is known of one connection of the game.
struct Client {
    session: contribute::Session,
    /// The player's own items, by identifier: (kind of item, roll). The game sends them when
    /// an exchange window opens; they are used to say what one of them is worth.
    /// Each is marked as carried or kept at the bank: a whole stock told again replaces what
    /// was known of its side, so that an item sold or used is not taken for one still held.
    owned: HashMap<u64, (u64, Vec<(u64, u64)>, bool)>,
    selling: selling::Selling,
    /// The character's kamas as last told, to tell the bank's stock from the character's.
    kamas: Option<u64>,
    heard: Instant,
    /// The program that holds this connection, once Windows has told.
    program: Option<u32>,
    /// What tells this character's notes from another's, without saying who it is (see
    /// `personal::Sources`), with the version of the game, and the notes held until both are
    /// known (see `personal::Stamp`).
    stamp: personal::Stamp,
    /// Whether what a run before kept of this connection has been looked for (see `personal::Connections`).
    looked_up: bool,
    /// Whether the game said on this connection which character was chosen: what the map
    /// lists tell is then not needed (see `Client::recognised`).
    chosen_seen: bool,
    /// The type name of the last message the game received on this connection, to tell the
    /// version of the game (see `fights::Fights::version_of`).
    heard_last: String,
    /// The character played, as the map lists tell it, for the background sharing (see `background::Played`).
    played: background::Played,
}

impl Default for Client {
    fn default() -> Self {
        Self {
            session: contribute::Session::default(),
            owned: HashMap::new(),
            selling: selling::Selling::default(),
            kamas: None,
            heard: Instant::now(),
            program: None,
            stamp: personal::Stamp::default(),
            looked_up: false,
            chosen_seen: false,
            heard_last: String::new(),
            played: background::Played::default(),
        }
    }
}

impl Client {
    /// The game has just said, at `at`, which character this connection plays. When it is
    /// another than before (the player went back to choose one), nothing known of the previous
    /// one is theirs: items, listings, kamas and pending requests are let go, what the previous
    /// one's notes still held leaves with its mark, and the notes take the new character's.
    /// Notes held before any character was known take this one's mark (see `personal::Stamp`).
    fn plays(&mut self, source: String, at: u64, notes: &personal::Notes) {
        if self.stamp.source == source {
            self.chosen_seen = true;
            return;
        }
        let mut stamp = std::mem::take(&mut self.stamp);
        if stamp.known {
            stamp.end(notes);
            stamp = stamp.next();
        }
        stamp.chosen(notes, source, at);
        *self = Client { program: self.program, looked_up: self.looked_up, chosen_seen: true, stamp, ..Client::default() };
    }

    /// The application was started after the character was chosen: the map lists tell which
    /// one this connection plays, once they leave no doubt (see `background::Played::sure`),
    /// and its notes then take that character's mark as if the choice had been seen. A mark a
    /// run before kept gives way to it. The choice, when the game says it, always wins: once it
    /// has been seen, the lists are not asked. Returns whether the mark has changed.
    fn recognised(&mut self, sources: &personal::Sources, at: u64, notes: &personal::Notes) -> bool {
        let Some(source) = self.played.sure().filter(|_| !self.chosen_seen).map(|identifier| sources.of(identifier)) else {
            return false;
        };
        if self.stamp.source == source {
            return false;
        }
        if self.stamp.known {
            self.stamp.end(notes);
            self.stamp = self.stamp.next();
        }
        self.stamp.chosen(notes, source, at);
        true
    }

    /// The connection has ended: what its notes still held leaves as it is.
    fn ended(mut self, notes: &personal::Notes) {
        self.stamp.end(notes);
    }
}

/// Keeps what a connection plays for a run to come (see `personal::Connections`), once its
/// character and the program that holds it are known.
fn remember(connections: &mut personal::Connections, key: (std::net::Ipv4Addr, u16), client: &Client, at: u64) {
    if let (Some(program), true) = (client.program, client.stamp.known) {
        connections.keep(personal::Kept { server: key.0, port: key.1, program, source: client.stamp.source.clone(), build: client.stamp.build.clone(), since: at });
    }
}

/// What the game's inventory messages are, by their type name, as heard since the application
/// started.
///
/// The game words the character's stock and the bank's the same way, and leaves out a total of
/// kamas that is zero. A type of message that has carried a total is a whole stock: when it
/// comes without one, the total is zero. A type that never has is not taken for one: the game
/// also tells an item that comes or goes in a message of the same shape, without kamas, and
/// that one is not a whole stock. A type that has carried something worn is the character's.
#[derive(Default)]
struct Stocks {
    whole: HashSet<String>,
    carried: HashSet<String>,
}

/// A whole stock, as read from its message.
#[derive(Debug, PartialEq)]
struct Stock {
    kind: &'static str,
    kamas: u64,
    /// Whether the game wrote the total: a total of zero it left out is written in the note
    /// (see `protocol::with_zero`).
    told: bool,
}

/// Type names of whole stocks remembered at most: the game has a few.
const STOCK_TYPES: usize = 64;

impl Stocks {
    /// What an inventory message of type `type_name` is: `None` when it is not a whole stock.
    /// `known`: the character's kamas as last told. The bank holds nothing worn and its kamas
    /// are not the character's; when the character's kamas are not known and nothing tells the
    /// two apart, the note says so, and the message is kept all the same.
    fn read(&mut self, type_name: &str, found: &Recognised, known: Option<u64>) -> Option<Stock> {
        let slots = found.content.get("slots").map(protocol::Value::list).unwrap_or_default();
        let told = found.content.get("kamas").and_then(protocol::Value::number);
        if told.is_some() && self.whole.len() < STOCK_TYPES {
            self.whole.insert(type_name.to_owned());
        }
        let kamas = told.or_else(|| self.whole.contains(type_name).then_some(0))?;
        let stored = slots.iter().all(|slot| slot.get("position").and_then(protocol::Value::number) == Some(STORED) && slot.get("mark").is_none());
        if !stored && self.carried.len() < STOCK_TYPES {
            self.carried.insert(type_name.to_owned());
        }
        let kind = match known {
            _ if !stored || self.carried.contains(type_name) => personal::INVENTORY,
            Some(known) if known == kamas => personal::INVENTORY,
            Some(_) => personal::BANK,
            None => personal::STOCK,
        };
        Some(Stock { kind, kamas, told: told.is_some() })
    }
}

/// The character a message says was chosen, by the number the game gives it.
fn chosen_character(found: &Recognised) -> Option<u64> {
    if found.name != "character_chosen" {
        return None;
    }
    found.content.get("chosen")?.get("character")?.get("identifier")?.number()
}

/// The numbers a message keeps under `name`.
fn numbers(found: &Recognised, name: &str) -> Vec<u64> {
    found.content.get(name).map(protocol::Value::list).unwrap_or_default().iter().filter_map(protocol::Value::number).collect()
}

/// Receives the game's messages from the capture service, reconnecting as needed.
fn read_game(app: &AppHandle, chosen: &settings::Shared, marks: &marks::Marks, interest: &Interest, front: &Front, sent: journal::Journal, fought: fights::Fights) {
    let definitions = Definitions::parse(BUNDLED).expect("bundled definitions are valid");
    let mut reading = Reading { known: true, ..Reading::default() };
    let effects = forge::Effects::parse(forge::BUNDLED_EFFECTS).expect("bundled effects are valid");
    let workshop = Arc::new(Mutex::new(workshop::Workshop::new(effects)));
    let access = chosen.get();
    // What may leave of a message the game received: the fields the definitions describe.
    let described = |body: &[u8]| definitions.described(Direction::In, body);
    let outbox = contribute::Outbox::open(contribute::outbox_file());
    outbox.reduce(described);
    let servers = servers::Servers::start(&definitions, settings::folder().map(|folder| folder.join("hosts.json")));
    let lookups = service::start(app.clone(), access.address().to_owned(), workshop.clone(), marks.clone(), chosen.clone(), sent.clone());
    let earned = Arc::new(Mutex::new(tally::Tally::load(settings::folder().map(|folder| folder.join("tally.json")))));
    app.state::<Counted>().tenths.store(earned.lock().expect("tally").tenths(), Ordering::Relaxed);
    let windows = app.clone();
    let notes = personal::Notes::open(personal::notes_file());
    notes.start_sending(access.address().to_owned(), chosen.clone(), sent.clone());
    // What the game says on its own: the time played and the characters met.
    let behind = background::Background::open(settings::folder().map(|folder| folder.join("background.json")));
    let behind_journal = sent.clone();
    behind.start_telling(access.address().to_owned(), chosen.clone(), app.state::<Attention>().0.clone(), move |server, met, points| behind_journal.background(server, met, points));
    // The player's fights, each sent to their account once it has ended.
    fought.start_sending(access.address().to_owned(), chosen.clone(), sent.clone());
    // The account is looked after more closely while the window is on screen, and at once
    // when it has just come to the front.
    let window = app.clone();
    let watch = contribute::Watch {
        period: Box::new(move || if window.get_webview_window("main").is_some_and(|main| main.is_visible().unwrap_or(false)) { ACCOUNT_SEEN } else { ACCOUNT_UNSEEN }),
        now: app.state::<Attention>().0.clone(),
    };
    outbox.start_sending(access.address().to_owned(), chosen.clone(), sent, watch, move |kept, account| {
        let mut earned = earned.lock().expect("tally");
        earned.credit(&kept);
        // With an account the service's count is the one that matters: it follows the player
        // from one machine to the next.
        let counted = windows.state::<Counted>();
        counted.tenths.store(account.map_or(earned.tenths(), |account| (account.points * 10.0).round() as u64), Ordering::Relaxed);
        counted.access.store(account.and_then(|account| account.access).unwrap_or(UNKNOWN), Ordering::Relaxed);
        counted.of_account.store(account.is_some(), Ordering::Relaxed);
        // The windows are told at once, game or no game, once the reading has a state to tell.
        let latest = windows.state::<Latest>().0.lock().expect("latest reading").clone();
        if latest.known {
            publish(&windows, &latest);
        }
    });
    // What is known of each connection of the game, by the address it goes to and the port it
    // leaves from: two games open at once do not answer each other's requests, nor share an
    // inventory or listings.
    let mut clients: HashMap<(std::net::Ipv4Addr, u16), Client> = HashMap::new();
    let sources = personal::Sources::open(settings::folder().map(|folder| folder.join("source.salt")));
    // The player's own record of the rune workshop, on this machine alone.
    let history = history::History::open(settings::folder());
    // Where what is said to a game that is not in front goes instead of the overlay's own state.
    let (marks_aside, interest_aside) = (marks::Marks::default(), Interest::default());
    let workshop_aside = Mutex::new(workshop::Workshop::new(forge::Effects::parse(forge::BUNDLED_EFFECTS).expect("bundled effects are valid")));
    let mut turns = front.turns.load(Ordering::Relaxed);
    let mut settled = Instant::now();
    let mut login = servers::Login::default();
    let mut window_shown = false;
    // A replayed recording is old: nothing of it is shared or kept as the player's own. Nor is
    // anything a trial copy hears while it records a visit (see `debug`).
    let replaying = settings::variable("REPLAY").is_some() || debug::recording();
    // What each connection still open plays, from one run to the next; and what the game's
    // inventory messages are. Nothing of a recording is kept.
    let mut connections = personal::Connections::open(if replaying { None } else { personal::connections_file() });
    let mut stocks = Stocks::default();
    // Where the games stand, asked of Windows every second; what is heard only backs it up.
    let heard = presence::Heard::default();
    let (named, names) = (servers.clone(), Definitions::parse(BUNDLED).expect("bundled definitions are valid"));
    presence::watch(app.clone(), heard.clone(), move |address| named.at(address).map(|server| (server, named.name(server, &names))), settings::variable("REPLAY").is_some());
    loop {
        let mut replayed = debug::replay();
        let reached = match debug::without_reader() {
            Some(error) => Err(error),
            None => connect(),
        };
        let mut pipe = match replayed.as_ref().map(|_| Err(std::io::ErrorKind::Other.into())).unwrap_or(reached) {
            Ok(pipe) => Some(pipe),
            Err(_) if replayed.is_some() => None,
            Err(error) => {
                // The service is from an older release, or not there yet (first run on this
                // machine). Nothing is installed from here: the window says what the service
                // is, and Windows only asks for permission once the player presses its button.
                // The window is brought up once, in case the application started hidden.
                reading.outdated = error.kind() == std::io::ErrorKind::InvalidData;
                reading.connected = false;
                publish(app, &reading);
                if !std::mem::replace(&mut window_shown, true) {
                    if let Some(main) = app.get_webview_window("main") {
                        let _ = main.show();
                    }
                }
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        reading.connected = true;
        reading.outdated = false;
        if !chosen.get().introduced && !chosen.get().welcoming {
            // The service was already there (the application was installed again): there is no
            // introduction to go through, the settings apply as they are. A first launch has
            // its setup instead, which shows the switch before Windows' list is touched.
            window::start_with_windows(chosen.introduce().autostart);
        }
        publish(app, &reading);
        let mut reported = Instant::now();
        let mut released = Instant::now() - RELEASE;
        let trace = settings::folder().map(|folder| (folder.join("trace.on"), folder.join("trace.jsonl")));
        while let Some(record) = match (&mut pipe, &mut replayed) {
            (Some(pipe), _) => read_record(pipe).ok(),
            (None, Some(recording)) => recording.next(),
            (None, None) => None,
        } {
            // Study mode, off unless a file named `trace.on` sits in the data folder: every
            // message is appended to a local file, to work out a part of the game that is not
            // understood yet. Nothing of it is ever sent.
            if let Some((flag, file)) = trace.as_ref().filter(|(flag, _)| (flag.exists() || debug::recording()) && !chosen.get().welcoming) {
                use std::io::Write;
                let _ = flag;
                if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
                    let name = typed_payload(&record.bytes).map(|(name, _)| name).unwrap_or_default();
                    let raw: String = record.bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                    let _ = writeln!(out, "{{\"t\": {:.3}, \"in\": {}, \"type\": \"{name}\", \"raw\": \"{raw}\"}}", record.unix_ms as f64 / 1000.0, record.incoming);
                }
            }
            heard.note((*record.server.ip(), record.client));
            let direction = if record.incoming { Direction::In } else { Direction::Out };
            let Some((type_name, body)) = typed_payload(&record.bytes) else {
                // Not a game message: the exchange with the connection server. The player's
                // choice names a server, the answer names its host. That is how a server the
                // definitions do not list yet gets known. Not before the first-launch setup is
                // over: until then this is let go like everything else.
                if let Some(found) = definitions.recognise_frame(direction, &record.bytes).filter(|found| chosen.get().listens_to(&found.name)) {
                    match found.name.as_str() {
                        "server_choice" => found.reference.into_iter().for_each(|server| login.chose(server as u32)),
                        "server_address" => {
                            let host = found.content.get("answer").and_then(|v| v.get("granted")).and_then(|v| v.get("server")).and_then(|v| v.get("host"));
                            if let (Some(server), Some(host)) = (login.answered(), host.and_then(protocol::Value::text)) {
                                servers.learn(server, host);
                            }
                        }
                        _ => {}
                    }
                }
                continue;
            };
            let server = servers.at(*record.server.ip());
            // The game is running: this minute counts as played (signed in, with the switch on:
            // see `background`), with the character this connection plays when the map lists
            // have told it.
            let noting = replayed.is_none() && !replaying;
            if let (true, Some(server)) = (noting, server) {
                let played = clients.get(&(*record.server.ip(), record.client)).and_then(|client| client.played.one());
                behind.heard(&chosen.get(), server, record.unix_ms, played);
            }
            // A fight under way, or a dungeon being crossed: what is kept, and what may leave of
            // it, is decided there (see `fights`, and `shapes` just after an update of the game).
            // Only what the game receives, and nothing of a recording played again.
            if record.incoming && replayed.is_none() && !replaying && chosen.get().records_fights() {
                fought.frame((*record.server.ip(), record.client), server, record.unix_ms, &type_name, body);
            }
            // Which connections are still there, and whose they are: asked of Windows when a
            // connection appears and every few seconds. One that has ended, or whose game has
            // opened another since (a change of server), is let go with everything known of it.
            let key = (*record.server.ip(), record.client);
            if replayed.is_none() && (!clients.contains_key(&key) || settled.elapsed() >= SETTLE) {
                settled = Instant::now();
                clients.entry(key).or_default().heard = Instant::now();
                let held = owners::connections();
                let gone = settle(&mut clients, held.as_deref(), key, record.server.port());
                // What the overlay showed came from a connection that is no more: it goes too.
                if gone.iter().any(|client| client.program == Some(front.program.load(Ordering::Relaxed))) {
                    front.turns.fetch_add(1, Ordering::Relaxed);
                    interest.forget();
                    marks.forget();
                    let _ = app.emit_to("overlay", "front", ());
                }
                gone.into_iter().for_each(|client| client.ended(&notes));
                if let Some(held) = &held {
                    let port = record.server.port();
                    connections.settle(&held.iter().filter(|one| one.remote_port == port).map(|one| (one.remote, one.local_port, one.program)).collect::<Vec<_>>());
                }
            }
            let silent: Vec<_> = clients.iter().filter(|(other, client)| **other != key && client.heard.elapsed() >= LIVE).map(|(other, _)| *other).collect();
            silent.iter().filter_map(|other| clients.remove(other)).for_each(|client| client.ended(&notes));
            let games = clients.len().max(1) + usize::from(!clients.contains_key(&key));
            let client = clients.entry(key).or_default();
            client.heard = Instant::now();
            // A connection the game had already opened when the application started: the
            // character it played, when a run before kept it.
            if let (false, false, Some(program)) = (client.looked_up, client.stamp.known, client.program) {
                client.looked_up = true;
                if let Some(kept) = connections.resume(key.0, key.1, program, || owners::started(program)) {
                    client.stamp.chosen(&notes, kept.source, record.unix_ms);
                    if !kept.build.is_empty() && client.stamp.build.is_empty() {
                        client.stamp.version(&notes, kept.build, record.unix_ms);
                    }
                }
            }
            // The version of the game this connection speaks, told by the names of its messages.
            if record.incoming {
                if client.stamp.build.is_empty() {
                    if let Some(game) = fought.version_of(&client.heard_last, &type_name) {
                        client.stamp.version(&notes, game, record.unix_ms);
                        let tools = chosen.get();
                        if tools.follow_trade || tools.follow_forge || tools.follow_profit {
                            remember(&mut connections, key, client, record.unix_ms);
                        }
                    }
                }
                client.heard_last.clone_from(&type_name);
            }
            // Is this the game the player is in? Only then does what it is told reach the
            // overlay. A connection whose program is not known is only trusted when it is
            // the only game there is: better nothing shown than something about another game.
            let in_front = front.program.load(Ordering::Relaxed);
            let shown = shows(client.program, in_front, games);
            if turns != front.turns.load(Ordering::Relaxed) {
                turns = front.turns.load(Ordering::Relaxed);
                let mut bench = workshop.lock().expect("workshop");
                bench.forget();
                debug::tell(app, "forge", &bench.view());
            }
            if shown {
                reading.server = server.map(|server| servers.name(server, &definitions));
            }
            let (marks, interest, bench_of) = if shown { (marks, interest, &*workshop) } else { (&marks_aside, &interest_aside, &workshop_aside) };
            let ask = |lookup: service::Lookup| {
                if shown {
                    let _ = lookups.send(lookup);
                }
            };
            if released.elapsed() >= RELEASE {
                // What was read on a server nobody knew, and that has a name since.
                released = Instant::now();
                contribute::release(|address| servers.at(address), described, |kind| chosen.get().shares(kind), record.unix_ms).into_iter().for_each(|reading| outbox.add(reading));
            }
            // A message that serves nothing the player has switched on is not looked at further.
            if let Some(found) = definitions.recognise(direction, body).filter(|found| chosen.get().listens_to(&found.name)) {
                interest.note(&found.name);
                let tools = chosen.get();
                // A character arrived where the player is: noted for the background sharing,
                // and of no use to anything else. The list of a map the player arrives on also
                // tells which character this connection plays.
                if found.name == "character_seen" || found.name == "map_actors" {
                    if let (true, Some(server)) = (noting, server) {
                        behind.saw(&tools, server, record.unix_ms, &found.content);
                        if found.name == "map_actors" {
                            client.played.arrived(server, &found.content);
                            if client.recognised(&sources, record.unix_ms, &notes) && !replaying && (tools.follow_trade || tools.follow_forge || tools.follow_profit) {
                                remember(&mut connections, key, client, record.unix_ms);
                            }
                        }
                    }
                }
                // The character this connection plays, when the game has just said so.
                if let Some(identifier) = chosen_character(&found) {
                    // Another character than the one this connection played: nothing known of
                    // the previous one is theirs. What was held until now takes this one's mark.
                    client.plays(sources.of(identifier), record.unix_ms, &notes);
                    if !replaying && (tools.follow_trade || tools.follow_forge || tools.follow_profit) {
                        remember(&mut connections, key, client, record.unix_ms);
                    }
                }
                // A note for the player's own tools: taken only when one that is on needs it.
                // It is the message as it came, reduced to the fields the definitions name. It
                // leaves with this connection's mark once the character is known (see below).
                let mut noted = Vec::new();
                let mut note = |kind: &str, reference: u64, body: Option<Vec<u8>>| {
                    if let (Some(server), Some(body)) = (server.filter(|_| tools.keeps(kind) && !replaying), body) {
                        noted.push(contribute::Reading::new(server, record.unix_ms, kind, reference, &type_name, &body));
                    }
                };
                let observed = client.session.observe(&found);
                // The marketplace: the lists shown, the item opened, what to ask about them.
                market::heard(&found, &client.session, observed, server, marks).into_iter().for_each(&ask);
                if debug::on() && shown && matches!(found.name.as_str(), "market_request" | "category_items") {
                    debug::note("lists", &marks.categories());
                }
                if let Some((kind, reference)) = observed {
                    // Only what the definitions describe of the message is queued, held or sent.
                    if let Some(body) = described(body).filter(|_| chosen.get().shares(kind) && !replaying) {
                        match server {
                            Some(server) => outbox.add(contribute::Reading::new(server, record.unix_ms, kind, reference, &type_name, &body)),
                            // Unknown server: kept aside under the address it came from, never sent as is.
                            None => contribute::hold(&record.server.ip().to_string(), record.unix_ms, kind, reference, &type_name, &body),
                        }
                    }
                }
                if matches!(found.name.as_str(), "workshop_placed" | "forge_result") {
                    let mut bench = bench_of.lock().expect("workshop");
                    let needed = if found.name == "forge_result" {
                        let (click, needed) = bench.played(&found.content, record.unix_ms as f64 / 1000.0, server);
                        click.iter().filter(|_| !replaying && shown).for_each(|click| history.rune(click));
                        note(personal::RUNE, found.reference.unwrap_or(0), described(body));
                        // A rune was played: the overlay shows what sharing its outcome earns.
                        if click.is_some() && shown {
                            debug::tell(app, "rune", &chosen.get().share_forge);
                        }
                        needed
                    } else {
                        note(personal::BENCH, found.reference.unwrap_or(0), described(body));
                        bench.placed(&found.content)
                    };
                    // The facts first, on this machine too: what the workshop said, as it said
                    // it, beside the history worked out from it.
                    if !replaying {
                        if let Some(plain) = described(body) {
                            history.workshop(&found.name, record.unix_ms, server, &plain);
                        }
                    }
                    if shown {
                        debug::tell(app, "forge", &bench.view());
                    }
                    // The item's lines are asked for the display and for what is shared, not
                    // for the player's follow-up of their rune work alone.
                    if let (Some(item), Some(server)) = (needed, server.filter(|_| tools.overlay_forge || tools.share_forge)) {
                        ask(service::Lookup::Template { server, item });
                    }
                }
                match found.name.as_str() {
                    // The game's own words for "bought" and "sold": numbers only, filed under
                    // the kind of item.
                    "purchase_notice" => note(personal::PURCHASE, numbers(&found, "values").first().copied().unwrap_or(0), described(body)),
                    "sale_notice" => note(personal::SALE, numbers(&found, "values").get(1).copied().unwrap_or(0), described(body)),
                    "offline_sales" => note(personal::SOLD_AWAY, found.content.get("sales").map_or(0, |sales| sales.list().len() as u64), described(body)),
                    // Their detail, once the player opens it: the last sales, those made while
                    // away the newest of them, filed under how many there are.
                    "own_sales" => note(personal::SOLD_DETAIL, found.content.get("sales").map_or(0, |sales| sales.list().len() as u64), described(body)),
                    // The sheet always comes whole: without a total of kamas, the total is zero.
                    "character_sheet" => {
                        let told = found.content.get("sheet").and_then(|sheet| sheet.get("kamas")).and_then(protocol::Value::number);
                        client.kamas = Some(told.unwrap_or(0));
                        note(personal::SHEET, 0, described(body).and_then(|plain| if told.is_some() { Some(plain) } else { protocol::with_zero(&plain, &[3, 3]) }));
                    }
                    // A listing put up or repriced is noted as told; one gone only when it is
                    // a listing that was known, its message being too plain to be trusted alone.
                    "listing_added" => note(personal::LISTED, found.content.get("item").and_then(|item| item.get("type")).and_then(protocol::Value::number).unwrap_or(0), described(body)),
                    "listing_changed" => note(personal::REPRICED, found.content.get("listing").and_then(|listing| listing.get("instance")).and_then(protocol::Value::number).unwrap_or(0), described(body)),
                    _ => {}
                }
                if found.name == "inventory" {
                    let slots = found.content.get("slots").map(protocol::Value::list).unwrap_or_default();
                    // A whole stock: the character's, or the bank's, which the game words the
                    // same way (see `Stocks`). The note carries the type name of the message,
                    // which tells them apart where this cannot.
                    let stock = stocks.read(&type_name, &found, client.kamas);
                    if let Some(&Stock { kind, kamas, told }) = stock.as_ref() {
                        if kind == personal::INVENTORY {
                            client.kamas = Some(kamas);
                        }
                        // The items are for buying and reselling, the kamas for the profits:
                        // a tool that is off does not get its part of the message.
                        let mut plain = described(body);
                        if !told {
                            plain = plain.and_then(|plain| protocol::with_zero(&plain, &[3]));
                        }
                        if !tools.follow_trade {
                            plain = plain.and_then(|plain| protocol::without_field(&plain, 1));
                        }
                        if !tools.follow_profit {
                            plain = plain.and_then(|plain| protocol::without_field(&plain, 3));
                        }
                        note(kind, slots.len() as u64, plain);
                        client.owned.retain(|_, (_, _, banked)| *banked != (kind == personal::BANK));
                    }
                    let banked = stock.is_some_and(|stock| stock.kind == personal::BANK);
                    for slot in slots {
                        let Some(item) = slot.get("item") else {
                            continue;
                        };
                        let roll: Vec<(u64, u64)> = item
                            .get("effects")
                            .map(protocol::Value::list)
                            .unwrap_or_default()
                            .iter()
                            .filter_map(|effect| Some((effect.get("effect")?.number()?, effect.get("value").and_then(protocol::Value::number).unwrap_or(0))))
                            .collect();
                        if let (Some(kind), Some(instance)) = (item.get("type").and_then(protocol::Value::number), item.get("instance").and_then(protocol::Value::number)) {
                            if !roll.is_empty() {
                                client.owned.insert(instance, (kind, roll, banked));
                            }
                        }
                    }
                }
                // The player's own listings: where does each stand against what is on sale?
                if client.selling.observe(&found.name, &found.content) {
                    if let Some(server) = server {
                        ask(service::Lookup::Standing { server, listings: client.selling.single() });
                    }
                    match found.name.as_str() {
                        "own_listings" => note(personal::LISTINGS, found.content.get("listings").map_or(0, |listings| listings.list().len() as u64), described(body)),
                        "listing_removed" => note(personal::UNLISTED, found.content.get("instance").and_then(protocol::Value::number).unwrap_or(0), described(body)),
                        _ => {}
                    }
                }
                // What this message noted leaves with the character's mark, or waits for it.
                noted.into_iter().for_each(|reading| client.stamp.note(&notes, reading, record.unix_ms));
                if found.name == "item_offers" {
                    if let Some(item) = market::open_item(&found) {
                        if shown {
                            debug::tell(app, "market", &item);
                        }
                        if let Some(server) = server {
                            // The player holds some of these: what are theirs worth?
                            let rolls: Vec<Vec<(u64, u64)>> =
                                client.owned.values().filter(|(kind, _, _)| *kind == item.item).map(|(_, roll, _)| roll.clone()).take(20).collect();
                            if !rolls.is_empty() {
                                ask(service::Lookup::Mine { server, item: item.item, rolls });
                            }
                        }
                    }
                }
            }
            // What this connection's notes held leaves once its character is known, or past its bound.
            client.stamp.tick(&notes, record.unix_ms);
            if reported.elapsed() >= REPORT {
                publish(app, &reading);
                reported = Instant::now();
            }
        }
        if replayed.is_some() {
            // The recording is over: leave the last state on screen until the trial ends.
            publish(app, &reading);
            loop {
                std::thread::sleep(Duration::from_secs(60));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_game_in_front_reaches_the_overlay() {
        // Eight games, each its own program; the player is in the third.
        let programs: Vec<u32> = (0..8).map(|at| 4_000 + at * 4).collect();
        let shown: Vec<bool> = programs.iter().map(|program| shows(Some(*program), programs[2], 8)).collect();
        assert_eq!(shown, vec![false, false, true, false, false, false, false, false]);
        // Two games, and Windows did not tell whose connection this is: nothing rather than a guess.
        assert!(!shows(None, programs[0], 2) && !shows(None, 0, 2));
        // One game: as before, whether or not its program is known, in front or not yet seen there.
        assert!(shows(None, 0, 1) && shows(None, programs[0], 1) && shows(Some(programs[0]), 0, 1) && shows(Some(programs[0]), programs[0], 1));
        // One game heard, but the window in front belongs to another program of the game.
        assert!(!shows(Some(programs[0]), programs[1], 1));
    }

    fn held(port: u16, remote: [u8; 4], program: u32) -> owners::Held {
        owners::Held { local_port: port, remote: remote.into(), remote_port: 5555, program }
    }

    #[test]
    fn a_game_that_changes_server_leaves_nothing_of_the_server_it_left() {
        let (first, second) = (([10, 0, 0, 1].into(), 50_001u16), ([10, 0, 0, 2].into(), 50_002u16));
        let mut clients: HashMap<(std::net::Ipv4Addr, u16), Client> = HashMap::new();
        // The game on its first server: an inventory, kamas, a mark of its character.
        let on_first = clients.entry(first).or_default();
        on_first.owned.insert(7, (2438, vec![(126, 40)], false));
        on_first.kamas = Some(5_000);
        let mark = on_first.stamp.source.clone();
        assert!(settle(&mut clients, Some(&[held(50_001, [10, 0, 0, 1], 4_000)]), first, 5555).is_empty());
        assert_eq!(clients[&first].program, Some(4_000));
        // The same game connects to another server. Windows still lists the first connection
        // for a moment: it is let go all the same, at once.
        clients.entry(second).or_default();
        let gone = settle(&mut clients, Some(&[held(50_001, [10, 0, 0, 1], 4_000), held(50_002, [10, 0, 0, 2], 4_000)]), second, 5555);
        assert_eq!(gone.iter().map(|client| client.program).collect::<Vec<_>>(), vec![Some(4_000)]);
        assert_eq!(clients.keys().copied().collect::<Vec<_>>(), vec![second]);
        // Nothing of the first server came along: no item, no kamas, not even the mark.
        let now = &clients[&second];
        assert!(now.owned.is_empty() && now.kamas.is_none() && now.stamp.source != mark && now.program == Some(4_000));
    }

    #[test]
    fn another_character_on_the_same_connection_starts_from_nothing() {
        let (sources, notes) = (personal::Sources::open(None), personal::Notes::open(None));
        let mut client = Client { program: Some(4_000), ..Client::default() };
        client.plays(sources.of(111), 1_000, &notes);
        client.owned.insert(7, (2438, vec![(126, 40)], false));
        client.kamas = Some(5_000);
        // The game says the same character again: nothing changes.
        client.plays(sources.of(111), 2_000, &notes);
        assert!(client.owned.len() == 1 && client.kamas == Some(5_000) && client.stamp.source == sources.of(111));
        // Another character: its mark, and nothing of the first one's.
        client.plays(sources.of(222), 3_000, &notes);
        assert!(client.owned.is_empty() && client.kamas.is_none() && client.stamp.source == sources.of(222) && client.program == Some(4_000));
    }

    #[test]
    fn a_kamas_reading_before_the_choice_takes_the_chosen_characters_mark() {
        let (sources, notes) = (personal::Sources::open(None), personal::Notes::open(None));
        let mut client = Client { program: Some(4_000), ..Client::default() };
        // The sheet with the kamas, 40 ms before the game says which character was chosen.
        client.stamp.note(&notes, contribute::Reading::new(290, 1_000_000, personal::SHEET, 0, "kwb", &[26, 2, 24, 7]), 1_000_000);
        client.plays(sources.of(111), 1_000_040, &notes);
        client.stamp.tick(&notes, 1_000_040 + 10_000);
        let waiting = notes.all();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].source, Some(sources.of(111)));
        // The player goes back to choose another character before the version is known: the
        // first one's notes leave with its mark, the second one's with the second's.
        let notes = personal::Notes::open(None);
        let mut client = Client::default();
        client.plays(sources.of(111), 0, &notes);
        client.stamp.note(&notes, contribute::Reading::new(290, 10, personal::SHEET, 0, "kwb", &[26, 2, 24, 7]), 10);
        client.plays(sources.of(222), 20, &notes);
        client.stamp.note(&notes, contribute::Reading::new(290, 30, personal::SHEET, 0, "kwb", &[26, 2, 24, 8]), 30);
        client.ended(&notes);
        assert_eq!(notes.all().iter().map(|note| note.source.clone().unwrap()).collect::<Vec<_>>(), vec![sources.of(111), sources.of(222)]);
    }

    /// What the game lists of a map the player arrives on: its number and the players on it.
    fn map_list(on: u64, players: &[u64]) -> protocol::Value {
        use protocol::Value;
        let record = |pairs: Vec<(&str, Value)>| Value::Record(pairs.into_iter().map(|(name, value)| (name.to_owned(), value)).collect());
        let rank = record(vec![("level", Value::Number(100))]);
        let player = |identifier: u64| {
            let who = record(vec![("player", record(vec![("details", record(vec![("rank", rank.clone())]))]))]);
            let look = record(vec![("skins", Value::List(vec![Value::Number(91)]))]);
            record(vec![("identifier", Value::Number(identifier)), ("actor", record(vec![("look", look), ("who", who)]))])
        };
        record(vec![("map", Value::Number(on)), ("characters", Value::List(players.iter().map(|&identifier| player(identifier)).collect()))])
    }

    #[test]
    fn a_connection_never_seen_choosing_gets_its_mark_after_enough_map_lists() {
        let (sources, notes) = (personal::Sources::open(None), personal::Notes::open(None));
        // The application started while the game was already playing: no choice will be seen.
        let mut client = Client::default();
        client.stamp.note(&notes, contribute::Reading::new(290, 0, personal::SHEET, 0, "kwb", &[26, 2, 24, 7]), 0);
        for (at, (on, players)) in [(84_805_897, &[7, 8][..]), (84_805_898, &[7][..]), (84_805_898, &[7, 9][..])].into_iter().enumerate() {
            client.played.arrived(290, &map_list(on, players));
            assert!(!client.recognised(&sources, at as u64 * 1000, &notes), "sure too early, on the list {at}");
        }
        // A third map: the one character in every list is taken, and what was held takes its mark.
        client.played.arrived(290, &map_list(84_805_899, &[7, 9]));
        assert!(client.recognised(&sources, 5_000, &notes));
        client.stamp.tick(&notes, 15_000);
        assert_eq!(notes.all().iter().map(|note| note.source.clone().unwrap()).collect::<Vec<_>>(), vec![sources.of(7)]);
        // The game then says another character was chosen: the choice wins, and the lists that
        // follow are not asked again.
        client.plays(sources.of(12), 20_000, &notes);
        for on in 0..5 {
            client.played.arrived(290, &map_list(84_806_000 + on, &[7]));
            assert!(!client.recognised(&sources, 21_000 + on, &notes));
        }
        assert_eq!(client.stamp.source, sources.of(12));
        // A mark a run before kept gives way to what the lists tell.
        let mut resumed = Client::default();
        resumed.stamp.chosen(&notes, sources.of(40), 0);
        for on in 0..3 {
            resumed.played.arrived(290, &map_list(84_807_000 + on, &[41, 50 + on]));
        }
        assert!(resumed.recognised(&sources, 3_000, &notes) && resumed.stamp.source == sources.of(41));
    }

    #[test]
    fn a_team_moving_together_leaves_the_connection_unknown() {
        let (sources, notes) = (personal::Sources::open(None), personal::Notes::open(None));
        let mut client = Client::default();
        let passing = client.stamp.source.clone();
        client.stamp.note(&notes, contribute::Reading::new(290, 0, personal::SHEET, 0, "kwb", &[26, 2, 24, 7]), 0);
        // Two characters on every map, however many maps: neither is taken.
        for on in 0..20 {
            client.played.arrived(290, &map_list(84_805_000 + on, &[20, 21, 30 + on]));
            assert!(!client.recognised(&sources, on * 60_000, &notes));
        }
        assert!(!client.stamp.known && notes.all().is_empty());
        // Held within the same bound as any connection whose character is not known.
        client.stamp.tick(&notes, 30 * 60 * 1000);
        assert_eq!(notes.all().iter().map(|note| note.source.clone().unwrap()).collect::<Vec<_>>(), vec![passing]);
    }

    /// An inventory message as the game words it: its slots (position, item type, instance),
    /// then its kamas when it says them.
    fn inventory(slots: &[(u64, u64, u64)], kamas: Option<u64>) -> Vec<u8> {
        fn varint(mut value: u64, out: &mut Vec<u8>) {
            while value >= 0x80 {
                out.push(value as u8 | 0x80);
                value >>= 7;
            }
            out.push(value as u8);
        }
        fn bytes(field: u64, content: &[u8], out: &mut Vec<u8>) {
            varint(field << 3 | 2, out);
            varint(content.len() as u64, out);
            out.extend_from_slice(content);
        }
        let mut out = Vec::new();
        for (position, kind, instance) in slots {
            let mut item = Vec::new();
            for (field, value) in [(6, *kind), (4, *instance), (5, 1)] {
                varint(field << 3, &mut item);
                varint(value, &mut item);
            }
            let mut slot = vec![8];
            varint(*position, &mut slot);
            bytes(2, &item, &mut slot);
            bytes(1, &slot, &mut out);
        }
        if let Some(kamas) = kamas {
            varint(3 << 3, &mut out);
            varint(kamas, &mut out);
        }
        out
    }

    #[test]
    fn an_emptied_bank_is_noted_with_zero() {
        let definitions = Definitions::parse(BUNDLED).unwrap();
        let read = |body: &[u8]| definitions.recognise(Direction::In, body).filter(|found| found.name == "inventory").expect("inventory");
        let mut stocks = Stocks::default();
        let bank: Vec<(u64, u64, u64)> = (0..12).map(|at| (STORED, 2_400 + at, 9_000 + at)).collect();
        let mut carried = bank.clone();
        carried.push((3, 8_000, 9_900)); // a ring worn
        // The character's stock, then the bank's, each with its kamas, then the bank emptied of its kamas.
        assert_eq!(stocks.read("iuf", &read(&inventory(&carried, Some(848_013))), None), Some(Stock { kind: personal::INVENTORY, kamas: 848_013, told: true }));
        assert_eq!(stocks.read("ivv", &read(&inventory(&bank, Some(23_970))), Some(848_013)), Some(Stock { kind: personal::BANK, kamas: 23_970, told: true }));
        let emptied = inventory(&bank, None);
        let stock = stocks.read("ivv", &read(&emptied), Some(848_013));
        assert_eq!(stock, Some(Stock { kind: personal::BANK, kamas: 0, told: false }));
        // What is noted says zero, and can be read again as the same message.
        let noted = protocol::with_zero(&definitions.described(Direction::In, &emptied).unwrap(), &[3]).unwrap();
        assert_eq!(read(&noted).content.get("kamas").and_then(protocol::Value::number), Some(0));
        // An item that comes or goes, in a message of the same shape that never carries kamas: not a stock.
        assert_eq!(stocks.read("iuu", &read(&inventory(&bank[..1].repeat(3), None)), Some(848_013)), None);
        // The character, all their items put away and their kamas spent: still the character's.
        assert_eq!(stocks.read("iuf", &read(&inventory(&bank, None)), Some(848_013)), Some(Stock { kind: personal::INVENTORY, kamas: 0, told: false }));
        // Before anything is known: as before, a stock with kamas is noted, one without is not.
        let mut fresh = Stocks::default();
        assert_eq!(fresh.read("ivv", &read(&emptied), None), None);
        assert_eq!(fresh.read("ivv", &read(&inventory(&bank, Some(5))), None), Some(Stock { kind: personal::STOCK, kamas: 5, told: true }));
    }

    #[test]
    fn a_character_with_nothing_worn_is_not_taken_for_the_bank() {
        let definitions = Definitions::parse(BUNDLED).unwrap();
        let read = |body: &[u8]| definitions.recognise(Direction::In, body).expect("inventory");
        let mut stocks = Stocks::default();
        let stored: Vec<(u64, u64, u64)> = (0..12).map(|at| (STORED, 2_400 + at, 9_000 + at)).collect();
        let mut carried = stored.clone();
        carried.push((3, 8_000, 9_900));
        stocks.read("iuf", &read(&inventory(&carried, Some(1_000))), None);
        // The ring taken off and kamas spent elsewhere: the type of the message says it is the character's.
        assert_eq!(stocks.read("iuf", &read(&inventory(&stored, Some(900))), Some(1_000)).map(|stock| stock.kind), Some(personal::INVENTORY));
        // Another type with all put away and other kamas: the bank, as before.
        assert_eq!(stocks.read("ivv", &read(&inventory(&stored, Some(5))), Some(900)).map(|stock| stock.kind), Some(personal::BANK));
    }

    /// A recorded login (the file `DCP_BENCH_LOGIN` names, written as `trace.jsonl` is): the
    /// game tells the kamas before the character, and the first note of kamas carries the
    /// character's mark all the same.
    #[test]
    fn a_recorded_login_notes_its_first_kamas_under_the_character() {
        let Some(file) = std::env::var_os("DCP_BENCH_LOGIN") else {
            return;
        };
        let definitions = Definitions::parse(BUNDLED).unwrap();
        let (sources, notes) = (personal::Sources::open(None), personal::Notes::open(None));
        let (mut client, mut stocks) = (Client::default(), Stocks::default());
        let (mut first_kamas, mut chosen) = (None, None);
        for line in std::fs::read_to_string(&file).expect("recording").lines() {
            let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let (Some(true), Some(raw), Some(t)) = (entry["in"].as_bool(), entry["raw"].as_str(), entry["t"].as_f64()) else {
                continue;
            };
            let at = (t * 1000.0).round() as u64;
            let frame: Vec<u8> = (0..raw.len() / 2).filter_map(|i| u8::from_str_radix(&raw[2 * i..2 * i + 2], 16).ok()).collect();
            let Some((type_name, body)) = typed_payload(&frame) else {
                continue;
            };
            let Some(found) = definitions.recognise(Direction::In, body) else {
                client.stamp.tick(&notes, at);
                continue;
            };
            if let Some(identifier) = chosen_character(&found) {
                chosen.get_or_insert((identifier, at));
                client.plays(sources.of(identifier), at, &notes);
            }
            let plain = definitions.described(Direction::In, body).unwrap();
            if found.name == "character_sheet" {
                first_kamas.get_or_insert(at);
                client.stamp.note(&notes, contribute::Reading::new(290, at, personal::SHEET, 0, &type_name, &plain), at);
            }
            if found.name == "inventory" {
                if let Some(stock) = stocks.read(&type_name, &found, client.kamas) {
                    client.stamp.note(&notes, contribute::Reading::new(290, at, stock.kind, 0, &type_name, &plain), at);
                }
            }
            client.stamp.tick(&notes, at);
        }
        client.ended(&notes);
        let ((identifier, chosen_at), first_kamas) = (chosen.expect("a character chosen"), first_kamas.expect("kamas told"));
        assert!(first_kamas < chosen_at, "the kamas came after the choice: this recording shows nothing");
        let waiting = notes.all();
        let first = waiting.iter().find(|note| note.kind == personal::SHEET).expect("the kamas noted");
        assert_eq!(first.at, first_kamas as f64 / 1000.0);
        assert_eq!(first.source, Some(sources.of(identifier)));
        assert!(waiting.iter().all(|note| note.source == Some(sources.of(identifier))));
        eprintln!("kamas told {} ms before the character; {} notes, all under the character's mark", chosen_at - first_kamas, waiting.len());
    }

    #[test]
    fn eight_games_stay_eight_and_one_that_closes_is_let_go() {
        let keys: Vec<(std::net::Ipv4Addr, u16)> = (0..8u16).map(|at| ([10, 0, 0, 1 + (at % 2) as u8].into(), 50_000 + at)).collect();
        let listed: Vec<owners::Held> = keys.iter().enumerate().map(|(at, key)| owners::Held { local_port: key.1, remote: key.0, remote_port: 5555, program: 4_000 + at as u32 * 4 }).collect();
        let mut clients: HashMap<(std::net::Ipv4Addr, u16), Client> = keys.iter().map(|key| (*key, Client::default())).collect();
        // Eight programs, eight connections, two servers: none replaces another.
        assert!(settle(&mut clients, Some(&listed), keys[0], 5555).is_empty());
        assert_eq!(clients.len(), 8);
        // The third game is closed: Windows lists its connection no more.
        let left: Vec<owners::Held> = listed.iter().copied().filter(|one| one.local_port != keys[2].1).collect();
        assert_eq!(settle(&mut clients, Some(&left), keys[0], 5555).iter().map(|client| client.program).collect::<Vec<_>>(), vec![Some(4_008)]);
        assert!(clients.len() == 7 && !clients.contains_key(&keys[2]));
        // The list could not be read: nothing is concluded, nobody is let go.
        assert!(settle(&mut clients, None, keys[0], 5555).is_empty());
        assert_eq!(clients.len(), 7);
        // The connection that has just spoken is never let go on the word of a list that
        // may be a moment behind.
        assert!(settle(&mut clients, Some(&[]), keys[0], 5555).len() == 6 && clients.contains_key(&keys[0]));
    }

    #[test]
    fn this_machines_count_is_never_shown_as_the_accounts() {
        // Signed in, at the start: this machine has counted 1 652,5, the account holds
        // 4 125,1 and the service has not answered yet. Nothing is shown, so that the
        // account's count does not arrive looking like 2 472,6 points just earned.
        assert_eq!(points_shown(true, false, 16_525), None);
        assert_eq!(points_shown(true, true, 41_251), Some(4125.1));
        // Without an account this machine's count is the only one there is.
        assert_eq!(points_shown(false, false, 16_525), Some(1652.5));
        // Just signed out: the last answer was about the account, the next one is not.
        assert_eq!(points_shown(false, false, 0), Some(0.0));
    }

    #[test]
    fn the_tray_says_the_state_in_the_approved_words() {
        let reading = |connected, outdated, playing| Reading { known: true, connected, outdated, playing, ..Reading::default() };
        assert_eq!(tooltip(&reading(true, false, true)), "DCP : à l'écoute de ton jeu");
        assert_eq!(tooltip(&reading(true, false, false)), "DCP : en attente du jeu");
        // The game open, at its login screen: said as such, and not as listened to.
        assert_eq!(tooltip(&Reading { open: true, ..reading(true, false, false) }), "DCP : Dofus ouvert, en attente de ta connexion");
        assert_eq!(tooltip(&Reading { open: true, ..reading(true, false, true) }), "DCP : à l'écoute de ton jeu");
        // The capture service is not there (stopped, or never allowed): whatever the game does,
        // nothing says it is listened to.
        for (open, playing) in [(true, true), (true, false), (false, false)] {
            assert_eq!(tooltip(&Reading { open, ..reading(false, false, playing) }), "DCP : écoute pas encore autorisée");
            assert_eq!(tooltip(&Reading { open, ..reading(false, true, playing) }), "DCP : écoute à mettre à jour");
        }
        assert_eq!(tooltip(&Reading::default()), "DCP");
        // The first-launch setup is not over: whatever the game does, that is what is said.
        for (connected, playing) in [(true, true), (true, false), (false, false)] {
            assert_eq!(tooltip(&Reading { welcoming: true, ..reading(connected, false, playing) }), "DCP : configuration à terminer, rien n'est écouté");
        }
        assert_eq!(tooltip(&Reading { welcoming: true, ..Reading::default() }), "DCP : configuration à terminer, rien n'est écouté");
    }

    /// The marketplace partly out of sight, in the pictures made from a recorded visit (see
    /// `locator`'s tests, `LOCATOR_HIDDEN`, and `cases` in the folder `DCP_BENCH_VISIT` points
    /// at): once found, it is followed on the band of its title as it is, instead of being lost
    /// and looked for on the whole screen four times a second.
    #[test]
    fn a_marketplace_partly_out_of_sight_stays_followed() {
        let Some(folder) = std::env::var_os("DCP_BENCH_VISIT").map(|folder| std::path::PathBuf::from(folder).join("cases")) else {
            return;
        };
        let mut followed = 0;
        for entry in std::fs::read_dir(&folder).expect("cases") {
            let path = entry.expect("case").path();
            let decoder = png::Decoder::new(std::fs::File::open(&path).expect("picture"));
            let mut reader = decoder.read_info().expect("png header");
            let mut rgb = vec![0; reader.output_buffer_size()];
            let info = reader.next_frame(&mut rgb).expect("png data");
            let (width, height) = (info.width as i32, info.height as i32);
            let bgra: Vec<u8> = rgb.chunks_exact(3).flat_map(|pixel| [pixel[2], pixel[1], pixel[0], 255]).collect();
            let area = game::Area { x: 0, y: 0, width: width as u32, height: height as u32 };
            let Some(at) = find(&Screen::new(&bgra, width as usize, height as usize, 4), GameWindow::Market, 1.0) else {
                continue;
            };
            let mut read = |part: game::Area| -> Option<Vec<u8>> {
                (part.x >= 0 && part.y >= 0 && part.x + part.width as i32 <= width && part.y + part.height as i32 <= height).then(|| {
                    (part.y..part.y + part.height as i32).flat_map(|y| bgra[((y * width + part.x) * 4) as usize..((y * width + part.x + part.width as i32) * 4) as usize].to_vec()).collect()
                })
            };
            let again = still_there(area, GameWindow::Market, &at, &mut read);
            assert!(again.is_some(), "{}: lost on the band of its title", path.display());
            // What shows of it is the same, seen on the band or on the whole picture.
            assert_eq!(again.and_then(|again| again.shown).map(|(from, to)| (from / 10, to / 10)), at.shown.map(|(from, to)| (from / 10, to / 10)), "{}", path.display());
            followed += 1;
        }
        eprintln!("{followed} marketplaces followed on the band of their title");
        assert!(followed >= 10);
    }
}
