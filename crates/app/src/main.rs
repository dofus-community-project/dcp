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
mod marks;
mod owners;
mod personal;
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

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

/// Whether a game has been heard talking to its server during this run.
pub fn playing(app: &AppHandle) -> bool {
    app.state::<Latest>().0.lock().expect("latest reading").playing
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
    /// The game has been seen talking to its server.
    playing: bool,
    /// Name of the game server of the game in front, once recognised.
    server: Option<String>,
    /// Names of the servers of every game heard lately: several can be open at once.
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

/// The item the player has open at the marketplace, as the game server just described it.
#[derive(Debug, Clone, Serialize)]
struct OpenItem {
    item: u64,
    /// Each offer as (identifier of that very item, price for one).
    offers: Vec<(u64, u64)>,
    /// Lowest price for one unit, when anything is on sale by the unit.
    cheapest: Option<u64>,
    /// When nothing sells by the unit: the smallest lot on sale, as (how many, price).
    lot: Option<(u32, u64)>,
    /// The game gave one line with the best price of each lot size, as it does for what
    /// stacks: that is not a count of listings.
    summary: bool,
}

fn open_item(found: &Recognised) -> Option<OpenItem> {
    let told = found.content.get("offers")?.list();
    // Prices by lot size: 1, 10, 100, 1000.
    let sizes = |offer: &protocol::Value| -> Vec<(u32, u64)> {
        let prices = offer.get("prices").map(protocol::Value::list).unwrap_or_default();
        prices.iter().zip([1u32, 10, 100, 1000]).filter_map(|(price, size)| Some((size, price.number().filter(|price| *price > 0)?))).collect()
    };
    let priced: Vec<Vec<(u32, u64)>> = told.iter().map(sizes).collect();
    let summary = priced.len() == 1 && (priced[0].len() > 1 || priced[0].first().is_some_and(|(size, _)| *size > 1));
    let lot = priced.iter().filter_map(|sizes| sizes.first().copied()).filter(|(size, _)| *size > 1).min();
    let offers: Vec<(u64, u64)> = told
        .iter()
        .filter_map(|offer| Some((offer.get("offer").and_then(protocol::Value::number).unwrap_or(0), offer.get("prices")?.list().first()?.number()?)))
        .filter(|(_, price)| *price > 0)
        .collect();
    let cheapest = offers.iter().map(|(_, price)| *price).min();
    Some(OpenItem { item: found.reference?, lot: lot.filter(|_| cheapest.is_none()), summary, offers, cheapest })
}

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

/// Tells the windows the state of the reading, with the latest counts, when either changed.
fn publish(app: &AppHandle, reading: &Reading) {
    let counted = app.state::<Counted>();
    let signed = !app.state::<settings::Shared>().get().token.is_empty();
    let reading = &Reading {
        shared: points_shown(signed, counted.of_account.load(Ordering::Relaxed), counted.tenths.load(Ordering::Relaxed)),
        access: Some(counted.access.load(Ordering::Relaxed)).filter(|left| *left != UNKNOWN),
        signed,
        welcoming: app.state::<settings::Shared>().get().welcoming,
        ..reading.clone()
    };
    {
        let state = app.state::<Latest>();
        let mut latest = state.0.lock().expect("latest reading");
        if serde_json::to_string(&*latest).ok() == serde_json::to_string(reading).ok() {
            return;
        }
        *latest = reading.clone();
    }
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_tooltip(Some(tooltip(reading)));
    }
    debug::tell(app, "reading", reading);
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
            update::watch(app.handle().clone(), app.state::<settings::Shared>().inner().clone(), fought_for_update);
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
/// How long the list must have been at rest before its marks are shown.
const SETTLED: Duration = Duration::from_millis(90);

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

/// What the overlay must show on the marketplace's list.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
struct ListMarks {
    /// The list is scrolling: marks leave at once, without ceremony.
    moving: bool,
    marks: Vec<marks::Mark>,
    /// Marks that have just gone because the player opened their item: the point is theirs.
    earned: Vec<marks::Mark>,
    /// The button of the open item's price history, when reading it is waiting.
    history: Option<Spot>,
    /// The same, just gone because the player read it.
    history_earned: Option<Spot>,
    /// What reading that history earns, in tenths of a point.
    history_gain: u32,
}

/// A square to point at, in pixels of the game's client area.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
struct Spot {
    x: i32,
    y: i32,
    size: i32,
}

/// The marketplace's list as it is followed from one beat to the next.
struct List {
    rows: Vec<locator::Row>,
    still_since: Instant,
    /// What each row was recognised as, for as long as the list has not moved: hovering a row
    /// or a tooltip passing over it changes what it looks like, not what it is.
    known: HashMap<i32, Vec<u64>>,
    /// Rows that could not be recognised, and when they were last tried.
    tried: HashMap<i32, Instant>,
    /// The strip of the list as it was last read: nothing is worked out again while it stays the same.
    strip: Vec<u8>,
    /// When rows were last told apart by their place in the list.
    apart: Option<Instant>,
    /// What each visible row was taken for, as last written to the journal while debugging.
    told: Vec<(i32, Vec<u64>)>,
    shown: ListMarks,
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
    let mut list = List { rows: Vec::new(), still_since: Instant::now(), known: HashMap::new(), tried: HashMap::new(), strip: Vec::new(), apart: None, told: Vec::new(), shown: ListMarks::default() };
    let mut load = debug::Load::default();
    let mut history: Option<Spot> = None;
    let mut history_looked = Instant::now();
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
                if marks.history_wanted() {
                    parts.push(history_band(area, market));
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
            let moved: Vec<GameWindow> = found
                .iter()
                .filter(|(window, at)| !still_there(area, **window, at, &mut read))
                .map(|(window, _)| *window)
                .collect();
            for window in moved {
                found.remove(&window);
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
        match (market, marks.history_wanted()) {
            (Some(market), true) => {
                if changed && have_history && history_looked.elapsed() >= HISTORY_LOOK {
                    history_looked = Instant::now();
                    history = match history {
                        Some(spot) => {
                            let around = game::Area { x: area.x + spot.x - 6, y: area.y + spot.y - 6, width: spot.size as u32 + 12, height: spot.size as u32 + 12 };
                            read(around)
                                .and_then(|pixels| locator::history_button(&Screen::new(&pixels, around.width as usize, around.height as usize, 4), market.scale))
                                .filter(|(x, y)| (x - 6).abs() <= 2 && (y - 6).abs() <= 2)
                                .map(|_| spot)
                        }
                        None => {
                            let band = history_band(area, &market);
                            let top = band.y - area.y;
                            read(band)
                                .and_then(|pixels| locator::history_button(&Screen::new(&pixels, band.width as usize, band.height as usize, 4), market.scale))
                                .map(|(x, y)| Spot { x, y: y + top, size: (locator::HISTORY_BUTTON * market.scale).round() as i32 })
                        }
                    };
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
                    let rows = list_rows(area, &market, &mut read, &mut list.strip);
                    load.strip += list_read.elapsed();
                    load.strips += 1;
                    if let Some(rows) = rows {
                        if rows.iter().map(|row| row.top).ne(list.rows.iter().map(|row| row.top)) {
                            list.still_since = Instant::now();
                            list.known.clear();
                            list.tried.clear();
                        }
                        list.rows = rows;
                    }
                }
                list_marks(area, &market, marks, &mut list)
            }
            None => ListMarks::default(),
        };
        load.list += began.elapsed();
        let now = ListMarks { history, history_gain: marks.history_gain(), ..now };
        tell_list(app, marks, &mut list, now);
    }
}

/// How often rows are told apart by their place in the list, while some are still in doubt.
const APART: Duration = Duration::from_millis(300);

/// How often a row of the list that was not recognised is tried again.
const RETRY: Duration = Duration::from_secs(3);

/// The list is read again at most this often while the picture keeps changing.
const LIST_EVERY: Duration = Duration::from_millis(50);

/// How often the price history button is looked for, or checked where it was found.
const HISTORY_LOOK: Duration = Duration::from_millis(200);

/// How often a window already found is checked.
const CHECK: Duration = Duration::from_millis(100);

/// The band that holds a window's title.
fn title_band(area: game::Area, at: &locator::Located) -> game::Area {
    let height = (90.0 * at.scale).round() as i32;
    game::Area { x: area.x + at.x - 4, y: area.y + at.y - 4, width: at.width + 8, height: (height + 8) as u32 }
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

/// The band, across the game, where the open item's panel shows its price history button.
fn history_band(area: game::Area, market: &locator::Located) -> game::Area {
    let top = (market.y - (10.0 * market.scale) as i32).max(0);
    let height = ((330.0 * market.scale) as i32).min(area.height as i32 - top).max(1);
    game::Area { x: area.x, y: area.y + top, width: area.width, height: height as u32 }
}

/// Whether a window is still where it was found, judged on the band that holds its title.
fn still_there(area: game::Area, window: GameWindow, at: &locator::Located, read: &mut impl FnMut(game::Area) -> Option<Vec<u8>>) -> bool {
    let band = title_band(area, at);
    let Some(pixels) = read(band) else {
        return false;
    };
    let screen = Screen::new(&pixels, band.width as usize, band.height as usize, 4);
    find(&screen, window, at.title_scale).is_some_and(|again| (again.x - 4).abs() <= 2 && (again.y - 4).abs() <= 2 && again.width.abs_diff(at.width) <= 3)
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

/// The rows of the marketplace's list, read on the thin strip of the screen that holds their
/// left edge and their icons. In pixels of the game's client area.
fn list_rows(area: game::Area, market: &locator::Located, read: &mut impl FnMut(game::Area) -> Option<Vec<u8>>, last: &mut Vec<u8>) -> Option<Vec<locator::Row>> {
    let strip = list_strip(area, market);
    let pixels = read(strip)?;
    if pixels == *last {
        return None; // the list has not changed: its rows stand
    }
    last.clone_from(&pixels);
    let screen = Screen::new(&pixels, strip.width as usize, strip.height as usize, 4);
    let (shift_x, shift_y) = (strip.x - area.x, strip.y - area.y);
    let in_strip = locator::Located { x: market.x - shift_x, y: market.y - shift_y, ..*market };
    // Windows gives its pictures with blue first.
    let mut rows = locator::market_rows(&screen, &in_strip, true);
    for row in &mut rows {
        row.top += shift_y;
        row.visible = (row.visible.0 + shift_y, row.visible.1 + shift_y);
    }
    Some(rows)
}

/// The marks for the marketplace's list as it was last seen.
fn list_marks(area: game::Area, market: &locator::Located, marks: &marks::Marks, list: &mut List) -> ListMarks {
    if list.still_since.elapsed() < SETTLED {
        return ListMarks { moving: true, ..ListMarks::default() };
    }
    if let Some((_, mouse_y)) = game::mouse_in(area) {
        // The row the player has just clicked is the item that opened, for as long as the
        // list rests: no need to recognise it.
        if let Some((top, item)) = marks.learn_from_click(&list.rows, mouse_y) {
            list.known.insert(top, vec![item]);
            list.tried.clear();
        }
    }
    if !marks.any_waiting() {
        list.known.clear(); // a new list, or nothing left to mark
        list.tried.clear();
        return ListMarks::default();
    }
    let (known, tried) = (&mut list.known, &mut list.tried);
    // Recognised once per rest of the list. An unrecognised row is tried again now and then:
    // the icons learnt change with time.
    for row in &list.rows {
        if known.contains_key(&row.top) || tried.get(&row.top).is_some_and(|at| at.elapsed() < RETRY) {
            continue;
        }
        let items = marks.could_be(row);
        if items.is_empty() {
            tried.insert(row.top, Instant::now());
        } else {
            known.insert(row.top, items);
        }
    }
    // Rows that could be several items: their place in the list may tell which.
    // The same goes for rows that were not recognised. Tried now and then, not at every picture.
    if list.rows.iter().any(|row| known.get(&row.top).map_or(true, |items| items.len() > 1)) && list.apart.map_or(true, |at| at.elapsed() >= APART) {
        list.apart = Some(Instant::now());
        let mut could_be: Vec<Vec<u64>> = list.rows.iter().map(|row| known.get(&row.top).cloned().unwrap_or_default()).collect();
        marks.tell_apart(&mut could_be);
        for (row, items) in list.rows.iter().zip(could_be) {
            if items.len() == 1 {
                known.insert(row.top, items);
            }
        }
    }
    let seen = list.rows.iter().filter_map(|row| marks.mark(market, row, known.get(&row.top)?)).collect();
    if debug::on() {
        let taken: Vec<(i32, Vec<u64>)> = list.rows.iter().map(|row| (row.top, known.get(&row.top).cloned().unwrap_or_default())).collect();
        if taken != list.told {
            debug::note("rows", &taken);
            list.told = taken;
        }
    }
    ListMarks { moving: false, marks: seen, ..ListMarks::default() }
}

/// Where the game says an item is when it is neither worn nor in a shortcut.
const STORED: u64 = 63;
/// The most items the service takes in one question about a list.
const WAITING_AT_MOST: usize = 5000;

/// How long a connection that has said nothing still counts as open when Windows could not
/// be asked. A game that is open speaks far more often than this.
const LIVE: Duration = Duration::from_secs(120);
/// How often Windows is asked which connections are still there.
const SETTLE: Duration = Duration::from_secs(5);

/// Brings what is known of the game's connections in line with what Windows lists (`held`;
/// `None` when the list could not be read: nothing is concluded then). A connection that is
/// listed no more has ended. A game holds one connection to its server: when the program of
/// the connection that has just spoken (`current`) holds others, older, they are behind it,
/// whether or not Windows still lists them for a moment. Returns the programs of the
/// connections let go.
fn settle(clients: &mut HashMap<(std::net::Ipv4Addr, u16), Client>, held: Option<&[owners::Held]>, current: (std::net::Ipv4Addr, u16), port: u16) -> Vec<u32> {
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
    let mut gone = Vec::new();
    clients.retain(|key, client| {
        let ended = *key != current && program_of(key).is_none();
        let replaced = *key != current && mine.is_some() && client.program == mine;
        if ended || replaced {
            gone.extend(client.program);
        }
        !(ended || replaced)
    });
    gone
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
    /// What tells this character's notes from another's, without saying who it is (see `personal::Sources`).
    source: String,
}

impl Default for Client {
    fn default() -> Self {
        Self { session: contribute::Session::default(), owned: HashMap::new(), selling: selling::Selling::default(), kamas: None, heard: Instant::now(), program: None, source: personal::Sources::passing() }
    }
}

impl Client {
    /// The game has just said which character this connection plays. When it is another
    /// than before (the player went back to choose one), nothing known of the previous one
    /// is theirs: items, listings, kamas and pending requests are let go, and the notes take
    /// the new character's mark.
    fn plays(&mut self, source: String) {
        if self.source != source {
            *self = Client { program: self.program, source, ..Client::default() };
        }
    }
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
    // A replayed recording is old: nothing of it is shared or kept as the player's own.
    let replaying = settings::variable("REPLAY").is_some();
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
            if let Some((flag, file)) = trace.as_ref().filter(|(flag, _)| flag.exists() && !chosen.get().welcoming) {
                use std::io::Write;
                let _ = flag;
                if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
                    let name = typed_payload(&record.bytes).map(|(name, _)| name).unwrap_or_default();
                    let raw: String = record.bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                    let _ = writeln!(out, "{{\"t\": {:.3}, \"in\": {}, \"type\": \"{name}\", \"raw\": \"{raw}\"}}", record.unix_ms as f64 / 1000.0, record.incoming);
                }
            }
            reading.playing = true;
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
            // The game is running and the player is signed in: this minute counts as played.
            let noting = replayed.is_none() && !replaying && chosen.get().notes_background();
            if let (true, Some(server)) = (noting, server) {
                behind.heard(server, record.unix_ms);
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
                let gone = settle(&mut clients, owners::connections().as_deref(), key, record.server.port());
                // What the overlay showed came from a connection that is no more: it goes too.
                if gone.contains(&front.program.load(Ordering::Relaxed)) {
                    front.turns.fetch_add(1, Ordering::Relaxed);
                    interest.forget();
                    marks.forget();
                    let _ = app.emit_to("overlay", "front", ());
                }
            }
            clients.retain(|other, client| *other == key || client.heard.elapsed() < LIVE);
            // The servers of the games that are open now, for the window; the one of the game
            // in front is what the overlay names.
            let mut live: Vec<u32> = clients.keys().filter_map(|(address, _)| servers.at(*address)).chain(server).collect();
            live.sort_unstable();
            live.dedup();
            reading.servers = live.iter().map(|server| servers.name(*server, &definitions)).collect();
            let games = clients.len().max(1) + usize::from(!clients.contains_key(&key));
            let client = clients.entry(key).or_default();
            client.heard = Instant::now();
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
                // and of no use to anything else.
                if found.name == "character_seen" || found.name == "map_actors" {
                    if let (true, Some(server)) = (noting, server) {
                        behind.saw(server, record.unix_ms, &found.content);
                    }
                }
                // The character this connection plays, when the game has just said so.
                if found.name == "character_chosen" {
                    let told = found.content.get("chosen").and_then(|chosen| chosen.get("character")).and_then(|character| character.get("identifier")).and_then(protocol::Value::number);
                    if let Some(identifier) = told {
                        // Another character than the one this connection played: nothing
                        // known of the previous one is theirs.
                        client.plays(sources.of(identifier));
                    }
                }
                let source = client.source.clone();
                // A note for the player's own tools: taken only when one that is on needs it.
                // It is the message as it came, reduced to the fields the definitions name.
                let note = |kind: &str, reference: u64, body: Option<Vec<u8>>| {
                    if let (Some(server), Some(body)) = (server.filter(|_| tools.keeps(kind) && !replaying), body) {
                        notes.add(contribute::Reading::new(server, record.unix_ms, kind, reference, &type_name, &body).from_source(&source));
                    }
                };
                let observed = client.session.observe(&found);
                if let Some((kind, reference)) = observed {
                    // The player has just opened a list of items: which of them need a look?
                    if let (true, Some(server)) = (kind == "liste", server) {
                        let items: Vec<u64> =
                            found.content.get("items").map(protocol::Value::list).unwrap_or_default().iter().filter_map(protocol::Value::number).collect();
                        marks.opened(items);
                        // Asked about every item the list can show, not only those on sale:
                        // the game lists the others too, and their price is wanted as well.
                        let mut items = marks.showable();
                        items.truncate(WAITING_AT_MOST);
                        ask(service::Lookup::Waiting { server, category: reference, items });
                    }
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
                    "character_sheet" => {
                        client.kamas = found.content.get("sheet").and_then(|sheet| sheet.get("kamas")).and_then(protocol::Value::number).or(client.kamas);
                        note(personal::SHEET, 0, described(body));
                    }
                    // A listing put up or repriced is noted as told; one gone only when it is
                    // a listing that was known, its message being too plain to be trusted alone.
                    "listing_added" => note(personal::LISTED, found.content.get("item").and_then(|item| item.get("type")).and_then(protocol::Value::number).unwrap_or(0), described(body)),
                    "listing_changed" => note(personal::REPRICED, found.content.get("listing").and_then(|listing| listing.get("instance")).and_then(protocol::Value::number).unwrap_or(0), described(body)),
                    _ => {}
                }
                if found.name == "inventory" {
                    let slots = found.content.get("slots").map(protocol::Value::list).unwrap_or_default();
                    // With a total of kamas the message is a whole stock: the character's, or
                    // the bank's, which the game words the same way. The bank holds nothing
                    // worn and its kamas are not the character's. When the character's kamas
                    // are not known the two cannot always be told apart: the note says so,
                    // and the message is kept all the same.
                    if let Some(kamas) = found.content.get("kamas").and_then(protocol::Value::number) {
                        let stored = slots.iter().all(|slot| slot.get("position").and_then(protocol::Value::number) == Some(STORED) && slot.get("mark").is_none());
                        let kind = match client.kamas {
                            _ if !stored => personal::INVENTORY,
                            Some(known) if known == kamas => personal::INVENTORY,
                            Some(_) => personal::BANK,
                            None => personal::STOCK,
                        };
                        if kind == personal::INVENTORY {
                            client.kamas = Some(kamas);
                        }
                        // The items are for buying and reselling, the kamas for the profits:
                        // a tool that is off does not get its part of the message.
                        let mut plain = described(body);
                        if !tools.follow_trade {
                            plain = plain.and_then(|plain| protocol::without_field(&plain, 1));
                        }
                        if !tools.follow_profit {
                            plain = plain.and_then(|plain| protocol::without_field(&plain, 3));
                        }
                        note(kind, slots.len() as u64, plain);
                        client.owned.retain(|_, (_, _, banked)| *banked != (kind == personal::BANK));
                    }
                    let banked = found.content.get("kamas").is_some() && client.kamas.is_some_and(|known| Some(known) != found.content.get("kamas").and_then(protocol::Value::number));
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
                if found.name == "sales_history" {
                    if let Some(item) = found.reference {
                        marks.history_read(item);
                    }
                }
                if found.name == "item_offers" {
                    if let Some(item) = open_item(&found) {
                        // The same message, empty, also says that a panel was closed: only the
                        // one that answers the player's request is an item being opened.
                        if observed.is_some() {
                            marks.looked_at(item.item);
                            marks.item_opened(item.item);
                            if let Some(server) = server {
                                ask(service::Lookup::History { server, item: item.item });
                            }
                        } else {
                            marks.item_closed(item.item);
                        }
                        if shown {
                            debug::tell(app, "market", &item);
                        }
                        // Prices only mean something on the server they were read on.
                        if let Some(server) = server {
                            ask(service::Lookup::Worth { server, item: item.item });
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
            if reported.elapsed() >= REPORT {
                publish(app, &reading);
                reported = Instant::now();
            }
        }
        reading.playing = false;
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

    fn varint(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return out;
            }
            out.push(byte | 0x80);
        }
    }

    fn number(field: u64, value: u64) -> Vec<u8> {
        [varint(field << 3), varint(value)].concat()
    }

    fn bytes(field: u64, content: &[u8]) -> Vec<u8> {
        [varint(field << 3 | 2), varint(content.len() as u64), content.to_vec()].concat()
    }

    /// The offers of item 2438 as the game words them, each given by its prices by lot size.
    fn offers(entries: &[&[u64]]) -> OpenItem {
        let definitions = Definitions::parse(BUNDLED).expect("bundled definitions are valid");
        let told: Vec<u8> = entries
            .iter()
            .enumerate()
            .flat_map(|(at, prices)| bytes(2, &[number(1, 9000 + at as u64), bytes(2, &prices.iter().flat_map(|price| varint(*price)).collect::<Vec<_>>()), number(5, 2438)].concat()))
            .collect();
        let found = definitions.recognise(Direction::In, &[number(1, 16), told, number(3, 2438)].concat()).expect("offers");
        open_item(&found).expect("open item")
    }

    #[test]
    fn the_bar_says_the_cheapest_unit_and_counts_listings_of_single_items() {
        let open = offers(&[&[125_000, 0, 0, 0], &[98_000, 0, 0, 0]]);
        assert_eq!((open.cheapest, open.lot, open.summary, open.offers.len()), (Some(98_000), None, false, 2));
        let one = offers(&[&[125_000, 0, 0, 0]]);
        assert_eq!((one.cheapest, one.summary, one.offers.len()), (Some(125_000), false, 1));
    }

    #[test]
    fn what_stacks_is_not_counted_as_one_listing_nor_said_absent_when_sold_by_lots_only() {
        // One line with the best price of each lot size: not a count of listings.
        let stacked = offers(&[&[120, 1_100, 10_500, 0]]);
        assert_eq!((stacked.cheapest, stacked.lot, stacked.summary), (Some(120), None, true));
        // Nothing by the unit: the smallest lot is said, not "nothing on sale".
        let lots = offers(&[&[0, 1_100, 10_500, 0]]);
        assert_eq!((lots.cheapest, lots.lot, lots.summary), (None, Some((10, 1_100)), true));
        let none = offers(&[]);
        assert_eq!((none.cheapest, none.lot, none.summary), (None, None, false));
    }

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
        let mark = on_first.source.clone();
        assert!(settle(&mut clients, Some(&[held(50_001, [10, 0, 0, 1], 4_000)]), first, 5555).is_empty());
        assert_eq!(clients[&first].program, Some(4_000));
        // The same game connects to another server. Windows still lists the first connection
        // for a moment: it is let go all the same, at once.
        clients.entry(second).or_default();
        let gone = settle(&mut clients, Some(&[held(50_001, [10, 0, 0, 1], 4_000), held(50_002, [10, 0, 0, 2], 4_000)]), second, 5555);
        assert_eq!(gone, vec![4_000]);
        assert_eq!(clients.keys().copied().collect::<Vec<_>>(), vec![second]);
        // Nothing of the first server came along: no item, no kamas, not even the mark.
        let now = &clients[&second];
        assert!(now.owned.is_empty() && now.kamas.is_none() && now.source != mark && now.program == Some(4_000));
    }

    #[test]
    fn another_character_on_the_same_connection_starts_from_nothing() {
        let sources = personal::Sources::open(None);
        let mut client = Client { program: Some(4_000), ..Client::default() };
        client.plays(sources.of(111));
        client.owned.insert(7, (2438, vec![(126, 40)], false));
        client.kamas = Some(5_000);
        // The game says the same character again: nothing changes.
        client.plays(sources.of(111));
        assert!(client.owned.len() == 1 && client.kamas == Some(5_000) && client.source == sources.of(111));
        // Another character: its mark, and nothing of the first one's.
        client.plays(sources.of(222));
        assert!(client.owned.is_empty() && client.kamas.is_none() && client.source == sources.of(222) && client.program == Some(4_000));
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
        assert_eq!(settle(&mut clients, Some(&left), keys[0], 5555), vec![4_008]);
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
        assert_eq!(tooltip(&Reading::default()), "DCP");
        // The first-launch setup is not over: whatever the game does, that is what is said.
        for (connected, playing) in [(true, true), (true, false), (false, false)] {
            assert_eq!(tooltip(&Reading { welcoming: true, ..reading(connected, false, playing) }), "DCP : configuration à terminer, rien n'est écouté");
        }
        assert_eq!(tooltip(&Reading { welcoming: true, ..Reading::default() }), "DCP : configuration à terminer, rien n'est écouté");
    }
}
