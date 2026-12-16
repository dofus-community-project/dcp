//! Which game server a connection belongs to.
//!
//! A price or a rune outcome means nothing without its server, and filed under the wrong one
//! it does harm. Every game server has its own host name, the one the login hands to the game
//! when the player picks a server, and the addresses that name resolves to belong to that
//! server alone. So the server of a connection is the one whose host name resolves to the
//! address the connection goes to. This holds whenever the application is started, before or
//! after the game, and across the several addresses a server answers from.
//!
//! The host names come from the definitions. A server that is not listed there is learnt the
//! first time the player logs on to it: the choice names the server, the answer its host.

use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use protocol::Definitions;

/// How often the host names are resolved again.
const REFRESH: Duration = Duration::from_secs(600);
/// Shortest time between two resolutions triggered by an address nobody knows.
const HURRY: Duration = Duration::from_secs(30);
/// How long after a choice at login its answer is expected.
const ANSWER: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Known {
    /// Server by address, as resolved.
    by_address: HashMap<Ipv4Addr, u32>,
    /// Host names learnt at login, by server, for servers the definitions do not list.
    learnt: HashMap<u32, String>,
    resolved: Option<Instant>,
}

/// Shared between the reading side, which asks, and the thread that resolves names.
#[derive(Clone)]
pub struct Servers {
    known: Arc<RwLock<Known>>,
    hosts: Arc<Vec<(u32, String)>>,
    file: Option<PathBuf>,
}

/// Builds the address table from host names. `resolve` gives the addresses of a host.
/// An address two servers would share is trusted for neither.
fn table(hosts: impl Iterator<Item = (u32, String)>, resolve: impl Fn(&str) -> Vec<Ipv4Addr>) -> HashMap<Ipv4Addr, u32> {
    let mut by_address: HashMap<Ipv4Addr, Option<u32>> = HashMap::new();
    for (server, host) in hosts {
        for address in resolve(&host) {
            by_address.entry(address).and_modify(|owner| if *owner != Some(server) { *owner = None }).or_insert(Some(server));
        }
    }
    by_address.into_iter().filter_map(|(address, owner)| Some((address, owner?))).collect()
}

fn lookup(host: &str) -> Vec<Ipv4Addr> {
    (host, reader::GAME_PORT)
        .to_socket_addrs()
        .map(|found| found.filter_map(|address| match address.ip() { IpAddr::V4(v4) => Some(v4), IpAddr::V6(_) => None }).collect())
        .unwrap_or_default()
}

impl Servers {
    /// Starts resolving the servers' host names, now and regularly. `file` keeps the host
    /// names learnt at login.
    pub fn start(definitions: &Definitions, file: Option<PathBuf>) -> Self {
        let learnt: HashMap<u32, String> =
            file.as_ref().and_then(|file| fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let hosts = definitions.servers.iter().map(|server| (server.id, server.host.clone())).collect();
        let servers = Self { known: Arc::new(RwLock::new(Known { learnt, ..Known::default() })), hosts: Arc::new(hosts), file };
        let background = servers.clone();
        std::thread::spawn(move || loop {
            background.resolve();
            std::thread::sleep(REFRESH);
        });
        servers
    }

    fn resolve(&self) {
        let learnt: Vec<(u32, String)> = self.known.read().expect("servers").learnt.iter().map(|(server, host)| (*server, host.clone())).collect();
        let found = table(self.hosts.iter().cloned().chain(learnt), lookup);
        let mut known = self.known.write().expect("servers");
        // A failed resolution (no network) must not erase what is known.
        if !found.is_empty() {
            known.by_address = found;
        }
        known.resolved = Some(Instant::now());
    }

    /// The server that answers from this address, if it is known.
    pub fn at(&self, address: Ipv4Addr) -> Option<u32> {
        let (found, stale) = {
            let known = self.known.read().expect("servers");
            (known.by_address.get(&address).copied(), known.resolved.is_some_and(|at| at.elapsed() > HURRY))
        };
        if found.is_none() && stale {
            // An address nobody knows: the names may have moved since they were resolved.
            self.known.write().expect("servers").resolved = Some(Instant::now());
            let again = self.clone();
            std::thread::spawn(move || again.resolve());
        }
        found
    }

    /// The login named the host of a server the player picked. Kept when the definitions do
    /// not already list that server.
    pub fn learn(&self, server: u32, host: &str) {
        if self.hosts.iter().any(|(listed, _)| *listed == server) {
            return;
        }
        {
            let mut known = self.known.write().expect("servers");
            if known.learnt.insert(server, host.to_owned()).as_deref() == Some(host) {
                return;
            }
            if let Some(file) = &self.file {
                if let Some(folder) = file.parent() {
                    let _ = fs::create_dir_all(folder);
                }
                if let Ok(text) = serde_json::to_string(&known.learnt) {
                    let _ = fs::write(file, text);
                }
            }
        }
        self.resolve();
    }

    /// What to call a server in the interface.
    pub fn name(&self, server: u32, definitions: &Definitions) -> String {
        definitions.servers.iter().find(|known| known.id == server).map_or_else(|| crate::i18n::say("server.numbered", &[("n", &server.to_string())]), |known| known.name.clone())
    }
}

/// Pairs the choice of a server at login with the answer that names its host.
#[derive(Default)]
pub struct Login {
    chosen: Option<(u32, Instant)>,
}

impl Login {
    pub fn chose(&mut self, server: u32) {
        self.chosen = Some((server, Instant::now()));
    }

    /// The answer arrived: the server it is about, if a choice was just made.
    pub fn answered(&mut self) -> Option<u32> {
        self.chosen.take().filter(|(_, at)| at.elapsed() <= ANSWER).map(|(server, _)| server)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(host: &str) -> Vec<Ipv4Addr> {
        match host {
            "a.example" => vec![Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(10, 0, 0, 2)],
            "b.example" => vec![Ipv4Addr::new(10, 0, 0, 3)],
            "c.example" => vec![Ipv4Addr::new(10, 0, 0, 3), Ipv4Addr::new(10, 0, 0, 4)],
            _ => Vec::new(),
        }
    }

    #[test]
    fn each_address_of_a_server_names_it() {
        let found = table([(290, "a.example".to_owned()), (294, "b.example".to_owned())].into_iter(), resolve);
        assert_eq!(found.get(&Ipv4Addr::new(10, 0, 0, 1)), Some(&290));
        assert_eq!(found.get(&Ipv4Addr::new(10, 0, 0, 2)), Some(&290));
        assert_eq!(found.get(&Ipv4Addr::new(10, 0, 0, 3)), Some(&294));
        assert_eq!(found.get(&Ipv4Addr::new(10, 0, 0, 9)), None);
    }

    #[test]
    fn an_address_two_servers_would_share_names_neither() {
        let found = table([(294, "b.example".to_owned()), (295, "c.example".to_owned()), (9, "nowhere.example".to_owned())].into_iter(), resolve);
        assert_eq!(found.get(&Ipv4Addr::new(10, 0, 0, 3)), None);
        assert_eq!(found.get(&Ipv4Addr::new(10, 0, 0, 4)), Some(&295));
    }

    #[test]
    fn an_answer_is_tied_to_the_choice_just_made_and_only_once() {
        let mut login = Login::default();
        assert_eq!(login.answered(), None);
        login.chose(800);
        assert_eq!(login.answered(), Some(800));
        assert_eq!(login.answered(), None);
    }
}
