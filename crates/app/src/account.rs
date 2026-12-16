//! The player's account: signing in through the browser.
//!
//! No password and nothing typed here. The application asks the price service for a link
//! and a short code, opens the link in the player's browser and shows the code; the page
//! shows the same code, which is how the player knows it is this application they are
//! connecting and not someone else's. Once they confirm on the site the application, which
//! was waiting, is handed its own access. That access is kept in the settings on this
//! machine and is what readings are sent with, so that what the service keeps is credited
//! to the player.
//!
//! Only one address is ever opened: the service's own, at its linking page, with a code made
//! of letters, digits and hyphens. Whatever else the network may answer is refused. The page is
//! opened in the language the application speaks: the site has one linking page per language,
//! named in each catalogue (`language.site`), and only those are opened.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::settings::Shared;

/// How often the service is asked whether the player has confirmed.
const ASK_EVERY: Duration = Duration::from_secs(3);
/// What this machine is called among the places the account is signed in, in the player's language.
fn label() -> &'static str {
    crate::i18n::text("account.label")
}

/// What the window shows of the account.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Account {
    /// The address signed in with, if any.
    pub email: Option<String>,
    /// A sign-in is under way: the code the page in the browser must show.
    pub code: Option<String>,
    /// The page to open, given as text when the browser could not be opened from here.
    pub address: Option<String>,
    /// What went wrong, in words for the player.
    pub error: Option<String>,
}

/// What went wrong, by the key of its words in the catalogues (see `i18n`). The first is said in
/// the account block when the service no longer accepts the access this machine held.
const EXPIRED: &str = "account.expired";
const UNREACHED: &str = "account.unreached";
const UNEXPECTED: &str = "account.unexpected";
const TOO_LATE: &str = "account.too_late";
const CANCELLED: &str = "account.cancelled";

/// The words of what went wrong, in the player's language.
fn said(problem: &str) -> Option<String> {
    Some(crate::i18n::text(problem).to_owned())
}

/// Whether the service refused the access itself. A network failure, or a service that is
/// unwell, says nothing about the account and never signs the player out.
pub fn refused_access(error: &ureq::Error) -> bool {
    matches!(error, ureq::Error::Status(401, _))
}

/// The sign-in under way, if any: a newer one, or a cancellation, ends the older one's wait.
/// The page to open is kept, to open it again when asked.
#[derive(Clone, Default)]
pub struct Pending {
    turn: Arc<AtomicU64>,
    page: Arc<Mutex<Option<String>>>,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).user_agent(crate::AGENT).build()
}

pub fn signed_in(settings: &Shared) -> Account {
    let chosen = settings.get();
    Account { email: Some(chosen.email).filter(|email| !email.is_empty()), error: if chosen.expired { said(EXPIRED) } else { None }, ..Account::default() }
}

#[tauri::command]
pub fn account(settings: State<Shared>) -> Account {
    signed_in(&settings)
}

/// What the service hands out to start a sign-in.
#[derive(Debug, Clone, PartialEq)]
struct Link {
    /// Known to this application alone: what it will be handed its access for.
    claim: String,
    /// Shown here and on the page, for the player to compare.
    code: String,
    page: String,
    /// Seconds the link stays good for.
    expires: u64,
}

/// Whether `page` is a linking page of the service at `base` and nothing else: its address,
/// the linking page the service names (`/lier`) or the one of a language the application speaks
/// (`/en/link`…, from the catalogues, never from the network), then a code of letters, digits
/// and hyphens. Nothing the network answers is opened unless it passes this.
fn allowed(base: &str, page: &str) -> bool {
    let Some(rest) = page.strip_prefix(base) else {
        return false;
    };
    let pages = std::iter::once("lier").chain(crate::i18n::languages().filter_map(|code| crate::i18n::catalogue(code)?.get("language.site")?.as_str()));
    let code = pages.filter_map(|path| rest.strip_prefix('/')?.strip_prefix(path)?.strip_prefix("?code=")).next();
    code.is_some_and(|code| (4..=32).contains(&code.len()) && code.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
}

/// The linking page of a code, in the language the application speaks now.
fn page_for(base: &str, code: &str) -> String {
    format!("{base}/{}?code={code}", crate::i18n::text("language.site"))
}

/// Asks the service for a link. The words of the error are for the player.
fn begin(base: &str) -> Result<Link, &'static str> {
    let asked = agent().post(&format!("{base}/v1/account/link")).set("Content-Type", "application/json").send_string(&serde_json::json!({ "label": label() }).to_string());
    let answer: serde_json::Value = match asked {
        Ok(reply) => reply.into_string().ok().and_then(|text| serde_json::from_str(&text).ok()).ok_or(UNEXPECTED)?,
        Err(ureq::Error::Transport(_)) => return Err(UNREACHED),
        Err(ureq::Error::Status(..)) => return Err(UNEXPECTED),
    };
    let text = |name: &str| answer[name].as_str().map(str::to_owned).ok_or(UNEXPECTED);
    let link = Link { claim: text("claim")?, code: text("code")?, page: text("url")?, expires: answer["expires"].as_u64().unwrap_or(900).min(3600) };
    // The page must be the service's own and carry the very code that is shown here.
    if !allowed(base, &link.page) || !link.page.ends_with(&format!("={}", link.code)) || link.claim.is_empty() {
        return Err(UNEXPECTED);
    }
    // Opened in the player's language: the same page, under the address the site gives it there.
    Ok(Link { page: page_for(base, &link.code), ..link })
}

/// How a wait for the player's confirmation ended.
#[derive(Debug, Clone, PartialEq)]
enum Outcome {
    /// The access handed to this machine, and the address of the account.
    Signed(String, String),
    Expired,
    Cancelled,
    Refused,
}

/// Asks the service, every `every`, whether the player has confirmed, for as long as the
/// link is good and `still` wanted. A network that blinks is waited out.
fn wait(base: &str, link: &Link, every: Duration, still: impl Fn() -> bool) -> Outcome {
    let began = Instant::now();
    loop {
        std::thread::sleep(every);
        if !still() {
            return Outcome::Cancelled;
        }
        if began.elapsed() > Duration::from_secs(link.expires) {
            return Outcome::Expired;
        }
        let asked = agent().post(&format!("{base}/v1/account/claim")).set("Content-Type", "application/json").send_string(&serde_json::json!({ "claim": link.claim, "label": label() }).to_string());
        match asked {
            Ok(reply) if reply.status() == 202 => {} // not confirmed yet
            Ok(reply) => {
                let answer = reply.into_string().ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
                if let Some((token, email)) = answer.as_ref().and_then(|answer| Some((answer["token"].as_str()?, answer["email"].as_str()?))) {
                    return Outcome::Signed(token.to_owned(), email.to_owned());
                }
            }
            Err(ureq::Error::Transport(_)) => {}
            // The service knows the link no more: it has expired there.
            Err(ureq::Error::Status(404 | 410, _)) => return Outcome::Expired,
            Err(ureq::Error::Status(..)) => return Outcome::Refused,
        }
    }
}

/// Opens the linking page in the player's browser, if it is the service's own.
fn open(base: &str, page: &str) -> bool {
    use std::os::windows::process::CommandExt;
    allowed(base, page) && std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", page]).creation_flags(0x0800_0000).spawn().is_ok()
}

/// Starts a sign-in: asks for a link, opens it in the browser, and waits in the background
/// for the player to confirm on the site.
#[tauri::command]
pub fn sign_in(settings: State<Shared>, pending: State<Pending>, app: AppHandle) -> Account {
    let base = settings.get().address().to_owned();
    settings.acknowledge(); // signing in again: the refusal has been read
    let link = match begin(&base) {
        Ok(link) => link,
        Err(problem) => return Account { error: said(problem), ..signed_in(&settings) },
    };
    let turn = pending.turn.fetch_add(1, Ordering::SeqCst) + 1;
    *pending.page.lock().expect("pending page") = Some(link.page.clone());
    let opened = open(&base, &link.page);
    let shown = Account { code: Some(link.code.clone()), address: (!opened).then(|| link.page.clone()), ..Account::default() };
    let (pending, settings) = (pending.inner().clone(), settings.inner().clone());
    std::thread::spawn(move || {
        let outcome = wait(&base, &link, ASK_EVERY, || pending.turn.load(Ordering::SeqCst) == turn);
        let told = match outcome {
            Outcome::Cancelled => return, // the window was told when it asked
            Outcome::Signed(token, email) => {
                settings.sign_in(&token, &email);
                signed_in(&settings)
            }
            Outcome::Expired => Account { error: said(TOO_LATE), ..signed_in(&settings) },
            Outcome::Refused => Account { error: said(UNEXPECTED), ..signed_in(&settings) },
        };
        *pending.page.lock().expect("pending page") = None;
        let _ = app.emit("account", &told);
    });
    shown
}

/// Opens the page of the sign-in under way again. When the browser could not be opened, the
/// address is handed back for the window to give it to copy.
#[tauri::command]
pub fn reopen_page(settings: State<Shared>, pending: State<Pending>) -> Option<String> {
    let page = pending.page.lock().expect("pending page").clone()?;
    (!open(settings.get().address(), &page)).then_some(page)
}

/// Stops waiting for the player to confirm.
#[tauri::command]
pub fn cancel_sign_in(settings: State<Shared>, pending: State<Pending>) -> Account {
    pending.turn.fetch_add(1, Ordering::SeqCst);
    *pending.page.lock().expect("pending page") = None;
    Account { error: said(CANCELLED), ..signed_in(&settings) }
}

/// Signs this machine out: its access is closed on the service and forgotten here.
#[tauri::command]
pub fn sign_out(settings: State<Shared>) -> Account {
    let chosen = settings.get();
    if !chosen.email.is_empty() {
        let base = chosen.address();
        let _ = agent().post(&format!("{base}/v1/account/sign-out")).set("Authorization", &format!("Bearer {}", chosen.token)).call();
        settings.sign_out();
    }
    signed_in(&settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::AtomicUsize;

/// Reads a whole request, body included, so that the answer never crosses it on the way.
    fn whole_request(stream: &mut std::net::TcpStream) -> String {
        use std::io::Read;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let mut request = Vec::new();
        let mut part = [0u8; 4096];
        loop {
            let text = String::from_utf8_lossy(&request).into_owned();
            if let Some(head) = text.find("\r\n\r\n") {
                let length = text.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|value| value.trim().parse::<usize>().ok())).unwrap_or(0);
                if request.len() >= head + 4 + length {
                    return text;
                }
            }
            match stream.read(&mut part) {
                Ok(read) if read > 0 => request.extend_from_slice(&part[..read]),
                _ => return text,
            }
        }
    }

    /// A service that answers each request, in turn, with what `answers` gives for its path
    /// and how many requests came before; it counts the requests it got.
    fn service(answers: impl Fn(&str, usize, &str) -> (u16, String) + Send + 'static) -> (String, Arc<AtomicUsize>) {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("listening");
        let base = format!("http://{}", listener.local_addr().expect("address"));
        let (asked, count, own) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), base.clone());
        let counted = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let text = whole_request(&mut stream);
                let path = text.split_whitespace().nth(1).unwrap_or("").to_owned();
                let (status, body) = answers(&path, count.fetch_add(1, Ordering::SeqCst), &own);
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = stream.write_all(format!("HTTP/1.1 {status} Told\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        (base, asked)
    }

    fn link_at(base: &str) -> String {
        format!(r#"{{"claim": "kept-here", "code": "ABCD-1234", "url": "{base}/lier?code=ABCD-1234", "expires": 900}}"#)
    }

    #[test]
    fn only_a_refused_access_signs_out_never_a_failing_service_or_network() {
        let answered = |status: u16| ureq::Error::Status(status, ureq::Response::new(status, "status", "").expect("response"));
        assert!(refused_access(&answered(401)));
        for status in [400, 403, 404, 413, 422, 429, 500, 502, 503] {
            assert!(!refused_access(&answered(status)), "{status}");
        }
        // Nothing listens there: a failure of the network, not an answer.
        let unreachable = ureq::AgentBuilder::new().timeout(Duration::from_millis(300)).build().get("http://127.0.0.1:9/").call().expect_err("no service there");
        assert!(matches!(unreachable, ureq::Error::Transport(_)) && !refused_access(&unreachable));
    }

    #[test]
    fn a_refused_access_is_said_in_the_account_block() {
        let settings = Shared::load(None);
        settings.sign_in("held", "someone@example.org");
        assert_eq!((signed_in(&settings).email.as_deref(), signed_in(&settings).error), (Some("someone@example.org"), None));
        settings.expire("held");
        assert_eq!(signed_in(&settings), Account { error: said(EXPIRED), ..Account::default() });
        assert_eq!(said(EXPIRED).as_deref(), Some("Ta connexion n'est plus valable. Reconnecte-toi pour continuer à partager."));
        settings.acknowledge();
        assert_eq!(signed_in(&settings), Account::default());
    }

    #[test]
    fn only_the_linking_page_of_the_service_is_ever_opened() {
        let base = "https://dofus-community-project.com";
        assert!(allowed(base, "https://dofus-community-project.com/lier?code=ABCD-1234"));
        // The linking page of each language the application speaks, and the one it opens now.
        for code in crate::i18n::languages() {
            let path = crate::i18n::catalogue(code).and_then(|own| own.get("language.site")?.as_str()).expect("a linking page");
            assert!(allowed(base, &format!("{base}/{path}?code=ABCD-1234")), "{code}");
        }
        assert_eq!(page_for(base, "ABCD-1234"), "https://dofus-community-project.com/fr/lier?code=ABCD-1234");
        assert!(allowed(base, &page_for(base, "ABCD-1234")));
        for page in [
            "https://dofus-community-project.com/fr/lier?code=ABCD-1234&next=https://elsewhere.example",
            "https://dofus-community-project.com/en/link?code=AB CD",
            "https://dofus-community-project.com/en/lier/../link?code=ABCD-1234",
            "https://dofus-community-project.com/xx/link?code=ABCD-1234",
            "https://dofus-community-project.com//en/link?code=ABCD-1234",
            "https://elsewhere.example/en/link?code=ABCD-1234",
            "https://elsewhere.example/lier?code=ABCD-1234",
            "https://dofus-community-project.com.elsewhere.example/lier?code=ABCD-1234",
            "https://dofus-community-project.com/lier?code=ABCD-1234&next=https://elsewhere.example",
            "https://dofus-community-project.com/lier?code=AB CD",
            "https://dofus-community-project.com/lier?code=\"&calc",
            "https://dofus-community-project.com/lier?code=",
            "https://dofus-community-project.com/autre?code=ABCD-1234",
            "http://dofus-community-project.com/lier?code=ABCD-1234",
            "file:///C:/Windows/System32/calc.exe",
            "calc.exe",
        ] {
            assert!(!allowed(base, page) && !open(base, page), "{page}");
        }
    }

    #[test]
    fn a_sign_in_starts_with_a_code_and_the_page_that_shows_it() {
        let (base, asked) = service(|path, _, base| if path == "/v1/account/link" { (200, link_at(base)) } else { (404, "{}".to_owned()) });
        let link = begin(&base).expect("a link");
        assert_eq!((link.code.as_str(), link.claim.as_str(), link.expires), ("ABCD-1234", "kept-here", 900));
        // Opened in the language the application speaks: French in the tests.
        assert_eq!(link.page, format!("{base}/fr/lier?code=ABCD-1234"));
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_page_the_network_gives_that_is_not_the_services_own_is_refused() {
        for answer in [
            r#"{"claim": "c", "code": "ABCD-1234", "url": "https://elsewhere.example/lier?code=ABCD-1234", "expires": 900}"#.to_owned(),
            r#"{"claim": "c", "code": "ABCD-1234", "url": "BASE/lier?code=WXYZ-9999", "expires": 900}"#.to_owned(), // not the code shown
            r#"{"claim": "", "code": "ABCD-1234", "url": "BASE/lier?code=ABCD-1234", "expires": 900}"#.to_owned(),
            r#"{"code": "ABCD-1234"}"#.to_owned(),
            "not json".to_owned(),
        ] {
            let (base, _) = service(move |_, _, base| (200, answer.replace("BASE", base)));
            assert_eq!(begin(&base), Err(UNEXPECTED));
        }
        let (unwell, _) = service(|_, _, _| (503, "{}".to_owned()));
        assert_eq!(begin(&unwell), Err(UNEXPECTED));
        assert_eq!(begin("http://127.0.0.1:9"), Err(UNREACHED));
    }

    fn link(base: &str, expires: u64) -> Link {
        Link { claim: "kept-here".to_owned(), code: "ABCD-1234".to_owned(), page: format!("{base}/lier?code=ABCD-1234"), expires }
    }

    #[test]
    fn the_wait_ends_with_the_access_once_the_player_has_confirmed() {
        // Not confirmed twice, then confirmed.
        let (base, asked) = service(|path, before, _| match (path, before) {
            ("/v1/account/claim", 0 | 1) => (202, "{}".to_owned()),
            ("/v1/account/claim", _) => (200, r#"{"token": "handed", "email": "someone@example.org"}"#.to_owned()),
            _ => (404, "{}".to_owned()),
        });
        let outcome = wait(&base, &link(&base, 900), Duration::from_millis(40), || true);
        assert_eq!(outcome, Outcome::Signed("handed".to_owned(), "someone@example.org".to_owned()));
        assert_eq!(asked.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn the_wait_ends_when_the_link_expires_or_the_player_cancels() {
        let (base, asked) = service(|_, _, _| (202, "{}".to_owned()));
        // Good for no time at all: expired at the first look, without a question.
        assert_eq!(wait(&base, &link(&base, 0), Duration::from_millis(1100), || true), Outcome::Expired);
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        // Cancelled after three looks: nothing is asked after that.
        let looks = AtomicUsize::new(0);
        assert_eq!(wait(&base, &link(&base, 900), Duration::from_millis(30), || looks.fetch_add(1, Ordering::SeqCst) < 3), Outcome::Cancelled);
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        // The service has forgotten the link: expired there. Anything else it refuses ends the wait too.
        let (gone, _) = service(|_, _, _| (404, "{}".to_owned()));
        assert_eq!(wait(&gone, &link(&gone, 900), Duration::from_millis(30), || true), Outcome::Expired);
        let (unwell, _) = service(|_, _, _| (500, "{}".to_owned()));
        assert_eq!(wait(&unwell, &link(&unwell, 900), Duration::from_millis(30), || true), Outcome::Refused);
    }

    #[test]
    fn a_network_that_blinks_is_waited_out() {
        let looks = AtomicUsize::new(0);
        let unreachable = "http://127.0.0.1:9";
        assert_eq!(wait(unreachable, &link(unreachable, 900), Duration::from_millis(30), || looks.fetch_add(1, Ordering::SeqCst) < 2), Outcome::Cancelled);
    }
}
