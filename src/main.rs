//! Palique — local, offline voice dictation with Whisper on GPU or CPU.

mod audio;
mod clipboard;
mod config;
mod controller;
mod download;
mod engine;
mod hud;
mod inject;
mod ipc;
mod notify;
mod tray;
mod util;

use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP: &str = "\
Palique — local voice dictation (offline)

Usage:
  palique service                          Run the service (tray + shortcuts + IPC)
  palique toggle [--cursor|--clipboard]    Start or stop a dictation
  palique copy-last                        Copy the last transcription to the clipboard
  palique type-last                        Type the last transcription at the cursor
  palique setup                            Create the default config and download the model
  palique model download                   Download the configured model
  palique --version                        Show the version
  palique --help                           Show this help

The service starts automatically in the background when you use toggle/copy-last/type-last
and it is not running yet.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--help"] | ["-h"] | [] => {
            print!("{HELP}");
            0
        }
        ["--version"] | ["-V"] => {
            println!("palique {VERSION}");
            0
        }
        ["service"] => match controller::run_service() {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("palique: error: {e}");
                notify::error(&e);
                1
            }
        },
        ["setup"] => cmd_setup(),
        ["model", "download"] => cmd_model_download(),
        ["toggle"] => send_command("toggle"),
        ["toggle", "--cursor"] => send_command("toggle cursor"),
        ["toggle", "--clipboard"] => send_command("toggle clipboard"),
        ["copy-last"] => send_command("copy-last"),
        ["type-last"] => send_command("type-last"),
        _ => {
            eprintln!("palique: unknown command or incorrect arguments\n");
            eprint!("{HELP}");
            2
        }
    };
    ExitCode::from(code)
}

fn send_command(line: &str) -> u8 {
    if let Err(e) = ipc::ensure_service() {
        eprintln!("palique: {e}");
        return 1;
    }
    match ipc::request(line) {
        Ok(reply) => {
            if let Some(msg) = reply.strip_prefix("ok ") {
                println!("{msg}");
                0
            } else if let Some(msg) = reply.strip_prefix("err ") {
                eprintln!("palique: {msg}");
                1
            } else {
                println!("{reply}");
                0
            }
        }
        Err(e) => {
            eprintln!("palique: could not contact the service: {e}");
            1
        }
    }
}

fn cmd_setup() -> u8 {
    match config::write_default_config_if_missing() {
        Ok(true) => println!("Configuration created at {}", config::config_path().display()),
        Ok(false) => println!("Existing configuration: {}", config::config_path().display()),
        Err(e) => {
            eprintln!("palique: {e}");
            return 1;
        }
    }
    let cfg = match config::Config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("palique: {e}");
            return 1;
        }
    };
    if let Err(e) = std::fs::create_dir_all(config::models_dir()) {
        eprintln!("palique: could not create {}: {e}", config::models_dir().display());
        return 1;
    }
    match download::ensure_model(&cfg.model.name, false) {
        Ok(path) => {
            println!("Model ready at {}", path.display());
            0
        }
        Err(e) => {
            eprintln!("palique: {e}");
            1
        }
    }
}

fn cmd_model_download() -> u8 {
    let cfg = match config::Config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("palique: {e}");
            return 1;
        }
    };
    match download::ensure_model(&cfg.model.name, false) {
        Ok(path) => {
            println!("Model ready at {}", path.display());
            0
        }
        Err(e) => {
            eprintln!("palique: {e}");
            1
        }
    }
}
