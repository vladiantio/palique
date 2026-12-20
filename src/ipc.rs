//! IPC protocol over a Unix socket at `$XDG_RUNTIME_DIR/palique/palique.sock`.
//!
//! Each connection sends one line of text with a command and receives one reply
//! line: `ok <message>` or `err <message>`.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::config::{self, Target};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcCmd {
    /// `None` = use `delivery.default_target` from the configuration.
    Toggle(Option<Target>),
    CopyLast,
    TypeLast,
    Ping,
    Quit,
}

pub fn parse_request(line: &str) -> Result<IpcCmd, String> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    match parts.as_slice() {
        ["ping"] => Ok(IpcCmd::Ping),
        ["quit"] => Ok(IpcCmd::Quit),
        ["copy-last"] => Ok(IpcCmd::CopyLast),
        ["type-last"] => Ok(IpcCmd::TypeLast),
        ["toggle"] => Ok(IpcCmd::Toggle(None)),
        ["toggle", arg] => match Target::parse(arg) {
            Some(t) => Ok(IpcCmd::Toggle(Some(t))),
            None => Err(format!("unknown target: {arg}")),
        },
        _ => Err(format!("unknown command: {line:?}")),
    }
}

/// Thread that accepts connections and dispatches each command to the controller.
pub fn spawn_server(listener: UnixListener, tx: Sender<crate::controller::Event>) -> JoinHandle<()> {
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let tx = tx.clone();
            thread::spawn(move || handle_connection(stream, tx));
        }
    })
}

fn handle_connection(stream: UnixStream, tx: Sender<crate::controller::Event>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(mut reader) = stream.try_clone().map(BufReader::new) else {
        return;
    };
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() || line.len() > 512 {
        return;
    }
    let cmd = match parse_request(line.trim()) {
        Ok(cmd) => cmd,
        Err(e) => {
            let _ = write_reply(&stream, &format!("err {e}"));
            return;
        }
    };
    if cmd == IpcCmd::Ping {
        let _ = write_reply(&stream, &format!("ok pong {}", std::process::id()));
        return;
    }
    let (reply_tx, reply_rx): (SyncSender<String>, _) = mpsc::sync_channel(1);
    if tx
        .send(crate::controller::Event::Command {
            cmd,
            reply: Some(reply_tx),
        })
        .is_err()
    {
        let _ = write_reply(&stream, "err the service is not available");
        return;
    }
    let reply = match reply_rx.recv_timeout(Duration::from_secs(30)) {
        Ok(r) => r,
        Err(_) => "err timed out".to_string(),
    };
    let _ = write_reply(&stream, &reply);
}

fn write_reply(mut stream: &UnixStream, reply: &str) -> std::io::Result<()> {
    stream.write_all(reply.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()
}

/// Sends a command to the service and returns its reply line.
pub fn request(line: &str) -> std::io::Result<String> {
    let mut stream = UnixStream::connect(config::socket_path())?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    stream.write_all(line.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    reader.read_line(&mut reply)?;
    while reply.ends_with('\n') || reply.ends_with('\r') {
        reply.pop();
    }
    Ok(reply)
}

fn spawn_service_detached() -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("could not resolve the Palique executable: {e}"))?;
    config::ensure_runtime_dir().map_err(|e| format!("could not create the runtime directory: {e}"))?;
    let log_path = config::log_path();
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| format!("could not open {}: {e}", log_path.display()))?;
    let log_err = log
        .try_clone()
        .map_err(|e| format!("could not duplicate the log descriptor: {e}"))?;
    Command::new(exe)
        .args(["service", "run"])
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .process_group(0)
        .spawn()
        .map_err(|e| format!("could not start the service: {e}"))?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceStatus {
    Running { pid: Option<u32> },
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceStart {
    AlreadyRunning { pid: Option<u32> },
    Started { pid: Option<u32> },
}

/// Parses a `ping` reply: `ok pong <pid>` (or plain `ok pong` from an older service).
fn parse_pong(reply: &str) -> Option<Option<u32>> {
    if reply == "ok pong" {
        return Some(None);
    }
    let pid = reply.strip_prefix("ok pong ")?.trim().parse::<u32>().ok()?;
    Some(Some(pid))
}

/// Current service state, based on a `ping` over the socket.
pub fn service_status() -> ServiceStatus {
    match request("ping") {
        Ok(reply) => match parse_pong(&reply) {
            Some(pid) => ServiceStatus::Running { pid },
            None => ServiceStatus::Stopped,
        },
        Err(_) => ServiceStatus::Stopped,
    }
}

/// True if a live service responds to `ping`.
pub fn service_is_alive() -> bool {
    matches!(service_status(), ServiceStatus::Running { .. })
}

/// Starts the service in the background if it is not running yet.
pub fn start_service() -> Result<ServiceStart, String> {
    if let ServiceStatus::Running { pid } = service_status() {
        return Ok(ServiceStart::AlreadyRunning { pid });
    }
    spawn_service_detached()?;
    for _ in 0..100 {
        thread::sleep(Duration::from_millis(50));
        if let ServiceStatus::Running { pid } = service_status() {
            return Ok(ServiceStart::Started { pid });
        }
    }
    Err(format!(
        "the service did not respond; check {}",
        config::log_path().display()
    ))
}

/// Stops the service gracefully via IPC. Returns whether it was running.
pub fn stop_service() -> Result<bool, String> {
    if !service_is_alive() {
        return Ok(false);
    }
    let _ = request("quit");
    for _ in 0..100 {
        thread::sleep(Duration::from_millis(50));
        if !service_is_alive() {
            return Ok(true);
        }
    }
    Err(format!(
        "the service did not stop; check {}",
        config::log_path().display()
    ))
}

/// Ensures the service is alive, starting it in the background if needed.
pub fn ensure_service() -> Result<(), String> {
    start_service().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_requests() {
        assert_eq!(parse_request("ping"), Ok(IpcCmd::Ping));
        assert_eq!(parse_request("toggle"), Ok(IpcCmd::Toggle(None)));
        assert_eq!(
            parse_request("toggle cursor"),
            Ok(IpcCmd::Toggle(Some(Target::Cursor)))
        );
        assert_eq!(
            parse_request("toggle clipboard"),
            Ok(IpcCmd::Toggle(Some(Target::Clipboard)))
        );
        assert_eq!(parse_request("copy-last"), Ok(IpcCmd::CopyLast));
        assert_eq!(parse_request("type-last"), Ok(IpcCmd::TypeLast));
        assert_eq!(parse_request("quit"), Ok(IpcCmd::Quit));
    }

    #[test]
    fn rejects_unknown_requests() {
        assert!(parse_request("").is_err());
        assert!(parse_request("toggle teleport").is_err());
        assert!(parse_request("other-thing").is_err());
    }

    #[test]
    fn parses_pong_with_and_without_pid() {
        assert_eq!(parse_pong("ok pong 4321"), Some(Some(4321)));
        assert_eq!(parse_pong("ok pong"), Some(None));
        assert_eq!(parse_pong("ok pong 12x"), None);
        assert_eq!(parse_pong("ok pong "), None);
        assert_eq!(parse_pong("err nope"), None);
    }
}
