//! What the player has chosen, kept on this machine.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// In-game overlays.
    pub overlay_market: bool,
    pub overlay_forge: bool,
    /// What leaves this machine.
    pub share_market: bool,
    pub share_forge: bool,
    /// What the game says on its own while the player plays: the time played and the
    /// characters met (see `background`).
    pub share_background: bool,
    /// Personal tools on the site, each needing a little more of the game to be listened to.
    /// Off unless the player turns them on, one by one (see `keeps`). The last one orders
    /// what the others noted: it needs nothing of its own.
    pub follow_trade: bool,
    pub follow_forge: bool,
    pub follow_profit: bool,
    pub follow_log: bool,
    /// Start with Windows, in the notification area.
    pub autostart: bool,
    /// Install a newer version by itself when nothing is being played (see `update`).
    pub auto_update: bool,
    /// The last version an automatic installation was tried for: one try per version.
    pub update_tried: String,
    /// Address of the price service, when it is not the public one (see `address`), and
    /// access to it. Not shown in the window.
    pub service: String,
    pub token: String,
    /// The address of the account this machine is signed in to, if any.
    pub email: String,
    /// The service has refused the access this machine held: the player is signed out here
    /// and has not been told yet by signing in again.
    pub expired: bool,
    /// The player has been shown what starts with Windows, with its switch next to it. Until
    /// then nothing is added to what Windows starts.
    pub introduced: bool,
}

impl Default for Settings {
    fn default() -> Self {
        // Everything on: that is what gives the best experience, and each switch says what it does.
        Self { overlay_market: true, overlay_forge: true, share_market: true, share_forge: true, share_background: true, follow_trade: false, follow_forge: false, follow_profit: false, follow_log: false, autostart: true, auto_update: true, update_tried: String::new(), service: String::new(), token: String::new(), email: String::new(), expired: false, introduced: false }
    }
}

/// Where the price service lives: the site and its interface share one host.
pub const PUBLIC_SERVICE: &str = "https://dofus-community-project.com";

impl Settings {
    /// The address of the price service, without a trailing slash: the one the settings hold,
    /// or the public one when they hold none.
    pub fn address(&self) -> &str {
        let kept = self.service.trim().trim_end_matches('/');
        if kept.is_empty() { PUBLIC_SERVICE } else { kept }
    }

    /// Whether what the game says on its own is noted: signed in, and the switch left on.
    pub fn notes_background(&self) -> bool {
        self.share_background && !self.token.is_empty()
    }

    /// Whether readings of this kind may be sent.
    pub fn shares(&self, kind: &str) -> bool {
        match kind {
            "atelier" | "clic" => self.share_forge,
            _ => self.share_market,
        }
    }

    /// Whether a message of the game is of any use to what the player has switched on. The
    /// marketplace's messages serve its overlay and the sharing of prices, the workshop's
    /// serve its overlay and the sharing of rune outcomes: with both switches of a family off,
    /// its messages are dropped as they come, like everything the definitions do not describe.
    ///
    /// The player's tools add to this, each for what it needs and nothing else.
    pub fn listens_to(&self, message: &str) -> bool {
        let market = self.overlay_market || self.share_market;
        match message {
            // Recognised, and of no use to anything yet: not listened to.
            "crush_result" => false,
            // A character arriving where the player is: only for the background sharing.
            "character_seen" | "map_actors" => self.notes_background(),
            "workshop_placed" | "forge_result" => self.overlay_forge || self.share_forge || self.follow_forge,
            "purchase_notice" | "sale_notice" | "offline_sales" => self.follow_trade || self.follow_forge || self.follow_profit,
            "character_sheet" => self.follow_profit,
            // Which character a connection plays: to tell the notes of one from another's, and
            // so that what was known of the previous character (its items, its listings) is
            // not taken for the new one's. Its number stays on this machine.
            "character_chosen" => market || self.follow_trade || self.follow_forge || self.follow_profit,
            "inventory" | "own_listings" | "listing_added" | "listing_changed" | "listing_removed" => market || self.follow_trade || self.follow_profit,
            _ => market,
        }
    }

    /// Whether a kind of note about the player themselves is taken for one of their tools:
    /// buying and reselling, the follow-up of their rune work, their profits.
    pub fn keeps(&self, note: &str) -> bool {
        use crate::personal::{BANK, BENCH, INVENTORY, LISTED, LISTINGS, PURCHASE, REPRICED, RUNE, SALE, SHEET, SOLD_AWAY, STOCK, UNLISTED};
        match note {
            PURCHASE | SALE | SOLD_AWAY => self.follow_trade || self.follow_forge || self.follow_profit,
            LISTINGS | LISTED | REPRICED | UNLISTED => self.follow_trade || self.follow_profit,
            // The items for buying and reselling, the kamas for the profits: see `stock`.
            INVENTORY | BANK | STOCK => self.follow_trade || self.follow_profit,
            SHEET => self.follow_profit,
            BENCH | RUNE => self.follow_forge,
            _ => false,
        }
    }

    /// Sets a switch by its name; unknown names are ignored.
    pub fn switch(&mut self, name: &str, on: bool) -> bool {
        let target = match name {
            "overlay_market" => &mut self.overlay_market,
            "overlay_forge" => &mut self.overlay_forge,
            "share_market" => &mut self.share_market,
            "share_forge" => &mut self.share_forge,
            "share_background" => &mut self.share_background,
            "follow_trade" => &mut self.follow_trade,
            "follow_forge" => &mut self.follow_forge,
            "follow_profit" => &mut self.follow_profit,
            "follow_log" => &mut self.follow_log,
            "autostart" => &mut self.autostart,
            "auto_update" => &mut self.auto_update,
            _ => return false,
        };
        *target = on;
        true
    }
}

/// The settings, shared between the window and the reading side, and saved on every change.
#[derive(Clone)]
pub struct Shared {
    current: Arc<Mutex<Settings>>,
    file: Option<PathBuf>,
    /// Called when the access is found refused, to tell the window.
    told: Arc<OnceLock<Box<dyn Fn() + Send + Sync>>>,
}

impl Shared {
    pub fn load(file: Option<PathBuf>) -> Self {
        let text = file.as_ref().and_then(|file| fs::read_to_string(file).ok());
        let mut current: Settings = text.as_deref().and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default();
        // Settings written before the introduction existed belong to a player who already
        // uses the application: they have had the switch in front of them.
        let older = text.as_deref().and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok()).is_some_and(|kept| kept.get("introduced").is_none());
        current.introduced |= older;
        // The environment wins, for trials.
        for (name, target) in [("SERVICE", &mut current.service), ("TOKEN", &mut current.token)] {
            if let Some(value) = variable(name).and_then(|value| value.into_string().ok()).filter(|value| !value.is_empty()) {
                *target = value;
            }
        }
        Self { current: Arc::new(Mutex::new(current)), file, told: Arc::default() }
    }

    pub fn get(&self) -> Settings {
        self.current.lock().expect("settings").clone()
    }

    pub fn switch(&self, name: &str, on: bool) -> Settings {
        let mut current = self.current.lock().expect("settings");
        if current.switch(name, on) {
            self.save(&current);
        }
        current.clone()
    }

    /// The player has seen what starts with Windows. Returns the settings as they stand.
    pub fn introduce(&self) -> Settings {
        let mut current = self.current.lock().expect("settings");
        if !current.introduced {
            current.introduced = true;
            self.save(&current);
        }
        current.clone()
    }

    /// Keeps the access the service gave this machine for the player's account.
    pub fn sign_in(&self, token: &str, email: &str) {
        let mut current = self.current.lock().expect("settings");
        (current.token, current.email, current.expired) = (token.to_owned(), email.to_owned(), false);
        self.save(&current);
    }

    /// An automatic installation of `version` is about to be tried: it is not tried again.
    pub fn tried_update(&self, version: &str) {
        let mut current = self.current.lock().expect("settings");
        current.update_tried = version.to_owned();
        self.save(&current);
    }

    pub fn sign_out(&self) {
        let mut current = self.current.lock().expect("settings");
        (current.token, current.email, current.expired) = (String::new(), String::new(), false);
        self.save(&current);
    }

    /// What to do when the access is found refused: tell the window.
    pub fn on_expired(&self, tell: impl Fn() + Send + Sync + 'static) {
        let _ = self.told.set(Box::new(tell));
    }

    /// The service has refused `token`: this machine is signed out and the access is
    /// forgotten. Nothing more is sent until the player
    /// signs in again, and what was waiting to leave keeps waiting, as when they sign out
    /// themselves. Only counts for the access held now: an answer about one that has been
    /// replaced since changes nothing. True when it did sign this machine out.
    pub fn expire(&self, token: &str) -> bool {
        {
            let mut current = self.current.lock().expect("settings");
            if token.is_empty() || current.token != token {
                return false;
            }
            (current.token, current.email, current.expired) = (String::new(), String::new(), true);
            self.save(&current);
        }
        if let Some(tell) = self.told.get() {
            tell();
        }
        true
    }

    /// The player has read that their access was refused, or is signing in again.
    pub fn acknowledge(&self) {
        let mut current = self.current.lock().expect("settings");
        if current.expired {
            current.expired = false;
            self.save(&current);
        }
    }

    fn save(&self, current: &Settings) {
        if let Some(file) = &self.file {
            if let Some(folder) = file.parent() {
                let _ = fs::create_dir_all(folder);
            }
            if let Ok(text) = serde_json::to_string_pretty(current) {
                let _ = fs::write(file, text);
            }
        }
    }
}

/// A variable of the environment meant for the application: `DCP_<name>`, or the name it had
/// in earlier releases.
pub fn variable(name: &str) -> Option<OsString> {
    std::env::var_os(format!("DCP_{name}")).or_else(|| std::env::var_os(format!("PLAYER_TOOL_{name}")))
}

/// Name of the folder of everything the application keeps on this machine, under the user's
/// local application data, and the name it had in earlier releases.
const FOLDER: &str = "DCP";
const EARLIER_FOLDER: &str = "player-tool";

/// Folder of everything the application keeps on this machine.
///
/// Settled once per run. What an earlier release kept under its own name is brought over the
/// first time (see `bring_over`); should that fail, this run goes on with the earlier folder,
/// so that nothing the player has is out of reach, and the next run tries again.
pub fn folder() -> Option<PathBuf> {
    if cfg!(test) {
        // Tests never touch what the player keeps.
        return Some(std::env::temp_dir().join(format!("dcp-tests-{}", std::process::id())));
    }
    static SETTLED: OnceLock<Option<PathBuf>> = OnceLock::new();
    SETTLED
        .get_or_init(|| {
            let root = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
            let (earlier, current) = (root.join(EARLIER_FOLDER), root.join(FOLDER));
            Some(if bring_over(&earlier, &current).is_ok() { current } else { earlier })
        })
        .clone()
}

/// Brings what an earlier release kept in `earlier` over to `current`, once.
///
/// Nothing is done when `current` is already there (brought over before, or a new
/// installation) or when there is nothing to bring. Otherwise everything is copied to a
/// folder beside `current`, each copy is compared with its original, and only then is that
/// folder given its name: `current` either holds everything or does not exist. `earlier` is
/// never changed nor removed. True when something was brought over.
pub fn bring_over(earlier: &Path, current: &Path) -> io::Result<bool> {
    if current.exists() || !earlier.is_dir() {
        return Ok(false);
    }
    let mut name = current.file_name().unwrap_or_default().to_os_string();
    name.push(".incoming");
    let incoming = current.with_file_name(name);
    if incoming.exists() {
        fs::remove_dir_all(&incoming)?; // left by a run that was cut short
    }
    let brought = copy_all(earlier, &incoming).and_then(|()| fs::rename(&incoming, current));
    if brought.is_err() {
        let _ = fs::remove_dir_all(&incoming);
    }
    brought.map(|()| true)
}

/// Copies a folder and everything under it, checking each file against its original.
fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            copy_all(&source, &target)?;
        } else {
            fs::copy(&source, &target)?;
            if fs::read(&source)? != fs::read(&target)? {
                return Err(io::Error::other(format!("{} was not copied whole", source.display())));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    /// Everything that is listened to is declared once, in `definitions/listened.json`, and
    /// shown as declared: a message the definitions describe and the declaration does not
    /// name, a line the window or the README does not carry word for word, a switch that does
    /// not exist, all fail here. This is what guarantees that what is listened to is said.
    #[test]
    fn everything_listened_to_is_declared_and_shown() {
        let declared: serde_json::Value = serde_json::from_str(include_str!("../../../definitions/listened.json")).expect("the declaration reads");
        let definitions: serde_json::Value = serde_json::from_str(protocol::BUNDLED).expect("the definitions read");
        let (window, readme) = (include_str!("../ui/main.html"), include_str!("../../../README.md"));
        let mut named: Vec<&str> = declared["recognised_but_ignored"].as_array().expect("a list").iter().filter_map(|name| name.as_str()).collect();
        for group in declared["groups"].as_array().expect("groups") {
            let title = group["title"].as_str().expect("a title");
            assert!(window.contains(title), "the window does not show « {title} »");
            assert!(readme.contains(title), "the README does not show « {title} »");
            for switch in group["switches"].as_array().expect("switches") {
                let name = switch.as_str().expect("a name");
                assert!(Settings::default().switch(name, true), "no switch is called {name}");
            }
            for line in group["lines"].as_array().expect("lines") {
                let text = line["text"].as_str().expect("a text");
                // The tools' lines are written by the window when a tool is on: it carries them in its script.
                assert!(window.contains(text) || group["id"] == "tools", "the window does not show « {text} »");
                assert!(readme.contains(text), "the README does not show « {text} »");
                named.extend(line["messages"].as_array().expect("messages").iter().filter_map(|name| name.as_str()));
            }
        }
        for message in definitions["messages"].as_array().expect("messages") {
            let name = message["name"].as_str().expect("a name");
            assert_eq!(named.iter().filter(|known| **known == name).count(), 1, "{name} is listened to and declared {} time(s)", named.iter().filter(|known| **known == name).count());
        }
        for name in &named {
            assert!(definitions["messages"].as_array().expect("messages").iter().any(|message| message["name"] == *name), "{name} is declared and no definition describes it");
        }
    }


    use super::*;

    #[test]
    fn switches_are_saved_and_found_again() {
        let file = std::env::temp_dir().join(format!("settings-test-{}.json", std::process::id()));
        let _ = fs::remove_file(&file);
        let shared = Shared::load(Some(file.clone()));
        assert!(shared.get().share_forge && shared.get().shares("clic"));
        shared.switch("share_forge", false);
        shared.switch("no_such_switch", false);
        let again = Shared::load(Some(file.clone())).get();
        assert!(!again.share_forge && !again.shares("atelier") && again.shares("lots") && again.overlay_market);
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn an_access_the_service_refuses_signs_this_machine_out_once() {
        let file = std::env::temp_dir().join(format!("settings-expire-{}.json", std::process::id()));
        let _ = fs::remove_file(&file);
        let shared = Shared::load(Some(file.clone()));
        let told = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = told.clone();
        shared.on_expired(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        shared.sign_in("first", "someone@example.org");
        // An answer about an access that is not the one held changes nothing.
        assert!(!shared.expire("another") && !shared.expire(""));
        assert_eq!(shared.get().token, "first");
        assert!(shared.expire("first"));
        let now = shared.get();
        assert_eq!((now.token.as_str(), now.email.as_str(), now.expired), ("", "", true));
        // Told once: the same refusal heard again from another request does nothing more.
        assert!(!shared.expire("first"));
        assert_eq!(told.load(std::sync::atomic::Ordering::SeqCst), 1);
        // It holds across a restart, until the player signs in again.
        let again = Shared::load(Some(file.clone()));
        assert!(again.get().expired && again.get().token.is_empty());
        again.sign_in("second", "someone@example.org");
        assert!(!again.get().expired && !again.expire("first"));
        assert_eq!(again.get().token, "second");
        // Signing out by oneself is not a refusal.
        again.sign_out();
        assert_eq!((again.get().expired, again.get().email.as_str()), (false, ""));
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn a_family_of_messages_is_listened_to_while_one_of_its_switches_is_on() {
        let mut settings = Settings::default();
        assert!(settings.listens_to("item_offers") && settings.listens_to("forge_result"));
        (settings.overlay_market, settings.share_market) = (false, false);
        assert!(!settings.listens_to("item_offers") && !settings.listens_to("inventory") && !settings.listens_to("own_listings"));
        assert!(settings.listens_to("workshop_placed"));
        (settings.share_market, settings.overlay_forge) = (true, false);
        assert!(settings.listens_to("average_prices") && settings.listens_to("forge_result"));
        settings.share_forge = false;
        assert!(!settings.listens_to("forge_result") && !settings.listens_to("workshop_placed"));
    }

    #[test]
    fn a_tool_listens_to_what_it_needs_and_to_nothing_else() {
        let quiet = Settings { overlay_market: false, share_market: false, overlay_forge: false, share_forge: false, ..Settings::default() };
        for message in ["purchase_notice", "sale_notice", "character_sheet", "inventory", "own_listings", "forge_result", "item_offers"] {
            assert!(!quiet.listens_to(message), "{message}");
        }
        let profits = Settings { follow_profit: true, ..quiet.clone() };
        assert!(profits.listens_to("character_sheet") && profits.listens_to("purchase_notice") && profits.listens_to("inventory") && profits.listens_to("own_listings"));
        assert!(!profits.listens_to("forge_result") && !profits.listens_to("item_offers") && !profits.listens_to("sales_history"));
        let runes = Settings { follow_forge: true, ..quiet.clone() };
        assert!(runes.listens_to("forge_result") && runes.listens_to("workshop_placed") && runes.listens_to("sale_notice"));
        assert!(!runes.listens_to("character_sheet") && !runes.listens_to("inventory"));
        // The fourth tool orders what the others noted: it listens to nothing.
        let thread = Settings { follow_log: true, ..quiet };
        assert!(!thread.listens_to("purchase_notice") && !thread.keeps(crate::personal::PURCHASE));
    }

    #[test]
    fn the_public_service_is_used_unless_the_settings_name_another() {
        let mut settings = Settings::default();
        assert_eq!(settings.address(), "https://dofus-community-project.com");
        settings.service = "https://elsewhere.example/ ".to_owned();
        assert_eq!(settings.address(), "https://elsewhere.example");
        // The public address is a default, not something written into the player's settings.
        let file = std::env::temp_dir().join(format!("settings-address-{}.json", std::process::id()));
        let _ = fs::remove_file(&file);
        let shared = Shared::load(Some(file.clone()));
        shared.switch("share_forge", false);
        assert!(fs::read_to_string(&file).expect("saved").contains(r#""service": """#));
        let _ = fs::remove_file(&file);
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("dcp-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("scratch folder");
        folder
    }

    #[test]
    fn what_an_earlier_release_kept_is_brought_over_once_and_left_where_it_was() {
        let root = scratch("bring");
        let (earlier, current) = (root.join("player-tool"), root.join("DCP"));
        fs::create_dir_all(earlier.join("nested")).expect("earlier folder");
        fs::write(earlier.join("settings.json"), r#"{"token": "secret", "email": "someone@example.org", "autostart": false}"#).expect("settings");
        fs::write(earlier.join("tally.json"), r#"{"tenths": 1331}"#).expect("tally");
        fs::write(earlier.join("shared.log"), "1797080072 lots 6773 server 290 36 bytes\n").expect("journal");
        fs::write(earlier.join("nested").join("icons.bin"), vec![7u8; 70_000]).expect("cache");
        fs::write(earlier.join("held.jsonl"), "").expect("empty file");

        assert!(bring_over(&earlier, &current).expect("brought over"));
        for name in ["settings.json", "tally.json", "shared.log", "held.jsonl", "nested/icons.bin"] {
            assert_eq!(fs::read(current.join(name)).expect(name), fs::read(earlier.join(name)).expect(name), "{name}");
        }
        assert!(!root.join("DCP.incoming").exists());
        // The account follows: the settings read from the new folder are the player's own.
        let kept = Shared::load(Some(current.join("settings.json"))).get();
        assert_eq!((kept.token.as_str(), kept.email.as_str(), kept.autostart, kept.introduced), ("secret", "someone@example.org", false, true));

        // Once only: what the player does afterwards is never overwritten by the earlier folder.
        fs::write(current.join("tally.json"), r#"{"tenths": 2000}"#).expect("tally");
        assert!(!bring_over(&earlier, &current).expect("nothing to do"));
        assert_eq!(fs::read_to_string(current.join("tally.json")).expect("tally"), r#"{"tenths": 2000}"#);
        assert_eq!(fs::read_to_string(earlier.join("tally.json")).expect("tally"), r#"{"tenths": 1331}"#);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_installation_has_nothing_to_bring_over() {
        let root = scratch("fresh");
        assert!(!bring_over(&root.join("player-tool"), &root.join("DCP")).expect("nothing to do"));
        assert!(!root.join("DCP").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_copy_cut_short_leaves_nothing_half_done() {
        let root = scratch("cut");
        let (earlier, current) = (root.join("player-tool"), root.join("DCP"));
        fs::create_dir_all(&earlier).expect("earlier folder");
        fs::write(earlier.join("settings.json"), r#"{"token": "secret"}"#).expect("settings");
        // What an interrupted run left behind is in the way: a file where the folder must go.
        fs::write(root.join("DCP.incoming"), "left over").expect("left over");
        assert!(bring_over(&earlier, &current).is_err());
        assert!(!current.exists());
        assert_eq!(fs::read_to_string(earlier.join("settings.json")).expect("settings"), r#"{"token": "secret"}"#);
        // Once the way is clear, the next run brings everything over.
        fs::remove_file(root.join("DCP.incoming")).expect("cleared");
        assert!(bring_over(&earlier, &current).expect("brought over"));
        assert_eq!(fs::read_to_string(current.join("settings.json")).expect("settings"), r#"{"token": "secret"}"#);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn nothing_starts_with_windows_before_the_player_was_shown_the_switch() {
        let file = std::env::temp_dir().join(format!("settings-intro-{}.json", std::process::id()));
        let _ = fs::remove_file(&file);
        let fresh = Shared::load(Some(file.clone()));
        assert!(fresh.get().autostart && !fresh.get().introduced);
        fresh.switch("autostart", false); // toggled on the introduction itself
        assert!(!Shared::load(Some(file.clone())).get().introduced);
        assert!(fresh.introduce().introduced && Shared::load(Some(file.clone())).get().introduced);
        // Settings from before the introduction existed: the player already uses the application.
        fs::write(&file, r#"{"autostart": true, "share_market": false}"#).expect("written");
        assert!(Shared::load(Some(file.clone())).get().introduced);
        let _ = fs::remove_file(&file);
    }
}
