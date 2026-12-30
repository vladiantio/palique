//! Palique — local, offline voice dictation (Whisper/TinyASR batch or Nemotron/TinyASR streaming).

mod agreement;
mod audio;
mod clipboard;
mod config;
mod controller;
mod download;
mod engine;
mod hud;
mod inject;
mod ipc;
mod nemo;
mod notify;
mod streaming;
mod tinyasr;
mod tray;
mod util;

use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP: &str = "\
Palique — local voice dictation (offline)

Usage:
  palique service <command>                Manage the service (start|stop|status|restart|run)
  palique toggle [--cursor|--clipboard]    Start or stop a dictation
  palique copy-last                        Copy the last transcription to the clipboard
  palique type-last                        Type the last transcription at the cursor
  palique setup                            Create the default config and download the model
  palique model download                   Download the configured model
  palique --version                        Show the version
  palique --help                           Show this help

The service starts automatically in the background when you use toggle/copy-last/type-last
and it is not running yet. Run 'palique service --help' for the service commands.
";

const SERVICE_HELP: &str = "\
Manage the Palique service.

Usage:
  palique service start    Start the service in the background
  palique service stop     Stop the service
  palique service status   Show whether the service is running
  palique service restart  Restart the service (reloads the configuration)
  palique service run      Run the service in the foreground
  palique service --help   Show this help
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["--help"] | ["-h"] | [] => {
            print!("{HELP}");
            0
        }
        ["--version"] | ["-V"] => {
            println!("palique {VERSION}");
            0
        }
        ["service"] => {
            eprint!("{SERVICE_HELP}");
            2
        }
        ["service", "--help"] | ["service", "-h"] => {
            print!("{SERVICE_HELP}");
            0
        }
        ["service", "run"] => match controller::run_service() {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("palique: error: {e}");
                notify::error(&e);
                1
            }
        },
        ["service", "start"] => cmd_service_start(),
        ["service", "stop"] => cmd_service_stop(),
        ["service", "status"] => cmd_service_status(),
        ["service", "restart"] => cmd_service_restart(),
        ["service", other] => {
            eprintln!("palique: unknown service command: {other}\n");
            eprint!("{SERVICE_HELP}");
            2
        }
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

fn pid_suffix(pid: Option<u32>) -> String {
    match pid {
        Some(pid) => format!(" (pid {pid})"),
        None => String::new(),
    }
}

fn cmd_service_start() -> u8 {
    match ipc::start_service() {
        Ok(ipc::ServiceStart::AlreadyRunning { pid }) => {
            println!("Palique service is already running{}", pid_suffix(pid));
            0
        }
        Ok(ipc::ServiceStart::Started { pid }) => {
            println!("Palique service started{}", pid_suffix(pid));
            0
        }
        Err(e) => {
            eprintln!("palique: {e}");
            1
        }
    }
}

fn cmd_service_stop() -> u8 {
    match ipc::stop_service() {
        Ok(true) => {
            println!("Palique service stopped");
            0
        }
        Ok(false) => {
            println!("Palique service is not running");
            0
        }
        Err(e) => {
            eprintln!("palique: {e}");
            1
        }
    }
}

fn cmd_service_status() -> u8 {
    match ipc::service_status() {
        ipc::ServiceStatus::Running { pid } => {
            println!("running{}", pid_suffix(pid));
            0
        }
        ipc::ServiceStatus::Stopped => {
            println!("stopped");
            1
        }
    }
}

fn cmd_service_restart() -> u8 {
    match ipc::stop_service() {
        Ok(was_running) => match ipc::start_service() {
            Ok(ipc::ServiceStart::Started { pid }) => {
                if was_running {
                    println!("Palique service restarted{}", pid_suffix(pid));
                } else {
                    println!("Palique service started{}", pid_suffix(pid));
                }
                0
            }
            Ok(ipc::ServiceStart::AlreadyRunning { pid }) => {
                println!("Palique service is already running{}", pid_suffix(pid));
                0
            }
            Err(e) => {
                eprintln!("palique: {e}");
                1
            }
        },
        Err(e) => {
            eprintln!("palique: {e}");
            1
        }
    }
}

fn cmd_setup() -> u8 {
    match config::write_default_config_if_missing() {
        Ok(true) => println!(
            "Configuration created at {}",
            config::config_path().display()
        ),
        Ok(false) => println!(
            "Existing configuration: {}",
            config::config_path().display()
        ),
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
        eprintln!(
            "palique: could not create {}: {e}",
            config::models_dir().display()
        );
        return 1;
    }
    download_configured_model(&cfg)
}

fn cmd_model_download() -> u8 {
    let cfg = match config::Config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("palique: {e}");
            return 1;
        }
    };
    download_configured_model(&cfg)
}

fn download_configured_model(cfg: &config::Config) -> u8 {
    let result = match cfg.engine.backend {
        config::EngineBackend::Whisper => download::ensure_model(&cfg.whisper.model, false),
        config::EngineBackend::Nemotron => {
            download::ensure_streaming_model(&cfg.nemotron.model, false)
        }
        config::EngineBackend::Tinyasr | config::EngineBackend::TinyasrStream => {
            match cfg.tinyasr_pack() {
                Ok(pack) => download::ensure_tinyasr_models(pack, false).map(|(asr, _)| asr),
                Err(e) => Err(e),
            }
        }
    };
    match result {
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
