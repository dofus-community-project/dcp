//! The capture service: the only part of the product that runs elevated.
//!
//! It does one thing. While the application is connected to its pipe, it listens to the
//! game's connection and forwards the messages. With no application connected it holds no
//! socket and reads nothing.
//!
//!   dcp-reader-service install [description]
//!                                   copy this program to a folder of its own under Program
//!                                   Files, register that copy as the service, with its
//!                                   firewall rule, in place of whatever was installed (elevated);
//!                                   the application gives the words Windows shows under the
//!                                   service's name, in the player's language
//!   dcp-reader-service uninstall    remove both, of this release and of earlier ones (elevated)
//!   (no argument)               started by Windows as a service

mod pipe;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reader::capture::{local_address, Listener};
use reader::channel::{write_hello, write_keepalive, write_record, Record};
use reader::GAME_PORT;
use windows_service::service::{
    ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
    ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

/// What Windows knows the service by, and the firewall rule made for its program.
const SERVICE_NAME: &str = "DcpReaderService";
const DISPLAY_NAME: &str = "DCP Reader Service";
const FIREWALL_RULE: &str = "DCP Reader Service";
/// The folder the service runs from, under Program Files, and its program there.
const HOME: &str = "DCP";
const PROGRAM: &str = "dcp-reader-service.exe";
/// The service and the firewall rule of earlier releases, replaced when this one is installed
/// and removed along with it.
const EARLIER: [(&str, &str); 1] = [("PlayerToolReader", "Player Tool Reader")];
const KEEPALIVE_EVERY: Duration = Duration::from_secs(2);

define_windows_service!(ffi_service_main, service_main);

fn main() {
    let outcome = match std::env::args().nth(1).as_deref() {
        Some("install") => install(std::env::args().nth(2).unwrap_or_default()),
        Some("uninstall") => uninstall(),
        _ => service_dispatcher::start(SERVICE_NAME, ffi_service_main).map_err(Into::into),
    };
    if let Err(error) = outcome {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// `description`: what Windows shows under the service's name, written by the application in the
/// player's language (see `crates/app/locales`). Only plain characters are kept, 500 at most.
fn install(description: String) -> Outcome {
    // Whatever is there goes first: this release installed before, or an earlier one under
    // the name it had then.
    uninstall()?;
    let executable = settle()?;
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )?;
    let service = manager.create_service(
        &ServiceInfo {
            name: OsString::from(SERVICE_NAME),
            display_name: OsString::from(DISPLAY_NAME),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: executable.clone(),
            launch_arguments: vec![],
            dependencies: vec![],
            account_name: None, // LocalSystem
            account_password: None,
        },
        ServiceAccess::CHANGE_CONFIG | ServiceAccess::START,
    )?;
    let description: String = description.chars().filter(|c| !c.is_control()).take(500).collect();
    if !description.trim().is_empty() {
        service.set_description(description)?;
    }
    // Without an inbound rule the firewall hides what the game receives from this process.
    netsh(&["add", "rule", &format!("name={FIREWALL_RULE}"), "dir=in", "action=allow",
            &format!("program={}", executable.display()), "enable=yes"])?;
    service.start::<&str>(&[])?;
    Ok(())
}

/// Removes the service and its firewall rule, of this release and of earlier ones. What is
/// not there is not an error: only failing to reach Windows' services is.
fn uninstall() -> Outcome {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    for (service, rule) in [(SERVICE_NAME, FIREWALL_RULE)].into_iter().chain(EARLIER) {
        remove(&manager, service, rule);
    }
    // The service's own copy of this program, unless it is the very program running.
    if let Some(home) = home() {
        if std::env::current_exe().ok().and_then(|running| running.parent().map(Path::to_path_buf)).as_deref() != Some(home.as_path()) {
            let _ = std::fs::remove_file(home.join(PROGRAM));
            let _ = std::fs::remove_dir(&home);
        }
    }
    Ok(())
}

/// Where the service runs from: a folder of its own under Program Files, which only an
/// administrator can write to. A service has the rights of the system; run from the
/// application's folder, which belongs to the player, any program of theirs could put another
/// program in its place. It also leaves the application free to replace its own files when it
/// updates, without the service holding one of them.
fn home() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("ProgramFiles")?).join(HOME))
}

/// Puts a copy of this program where the service runs from, and returns its path. Called once
/// the service is gone, so that nothing holds the copy an earlier installation left.
fn settle() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let running = std::env::current_exe()?;
    let home = home().ok_or("no Program Files folder")?;
    let program = home.join(PROGRAM);
    if running != program {
        std::fs::create_dir_all(&home)?;
        // Windows may hold the earlier copy for an instant after its service has stopped.
        let mut tries = 0;
        while let Err(error) = std::fs::copy(&running, &program) {
            tries += 1;
            if tries >= 30 {
                return Err(error.into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(program)
}

/// Stops and deletes one service, waits for Windows to let go of its name, and deletes its
/// firewall rule.
fn remove(manager: &ServiceManager, name: &str, rule: &str) {
    if let Ok(service) = manager.open_service(name, ServiceAccess::STOP | ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS) {
        if service.query_status().map_or(true, |status| status.current_state != ServiceState::Stopped) {
            let _ = service.stop();
        }
        let _ = service.delete();
        drop(service); // Windows only forgets a service once nothing holds it open
        for _ in 0..50 {
            if manager.open_service(name, ServiceAccess::QUERY_STATUS).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    // netsh fails when no rule has that name: nothing to remove.
    let _ = netsh(&["delete", "rule", &format!("name={rule}")]);
}

fn netsh(arguments: &[&str]) -> Outcome {
    let status = Command::new("netsh").args(["advfirewall", "firewall"]).args(arguments).status()?;
    if status.success() { Ok(()) } else { Err(format!("firewall rule: netsh exited with {status}").into()) }
}

fn service_main(_arguments: Vec<OsString>) {
    let status = |state, accepted| ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accepted,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    };
    let Ok(handle) = service_control_handler::register(SERVICE_NAME, move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            // The serving thread may be blocked waiting for the application: leave at once.
            std::process::exit(0);
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    }) else {
        return;
    };
    let _ = handle.set_service_status(status(ServiceState::Running, ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN));
    loop {
        if let Ok(mut client) = pipe::accept() {
            let _ = serve(&mut client);
        } else {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// Listens for as long as the application stays connected.
fn serve(client: &mut pipe::Client) -> std::io::Result<()> {
    write_hello(client)?;
    let mut listener = Listener::open(local_address()?, GAME_PORT)?;
    let mut last_write = std::time::Instant::now();
    loop {
        for frame in listener.poll()? {
            let unix_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
            write_record(client, &Record { incoming: frame.incoming, server: frame.server, client: frame.client, unix_ms, bytes: frame.bytes })?;
            last_write = std::time::Instant::now();
        }
        if last_write.elapsed() >= KEEPALIVE_EVERY {
            write_keepalive(client)?; // fails once the application is gone: the socket is then dropped
            last_write = std::time::Instant::now();
        }
    }
}
