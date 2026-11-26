//! Files the app keeps, all in the folder the exe sits in: the settings
//! file, state that must survive a restart, and the log.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use sb_core::config::{Config, DEFAULT_TEXT};
use sb_core::state::State;

use crate::signals;

static DEMO: AtomicBool = AtomicBool::new(false);

/// Demo runs write to their own log and never touch saved state.
pub fn set_demo(on: bool) {
    DEMO.store(on, Ordering::Relaxed);
}

/// The folder the exe is in. Nothing is written anywhere else.
pub fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `config.toml` beside the exe.
pub fn config_path() -> PathBuf {
    app_dir().join("config.toml")
}

pub fn config_modified() -> Option<SystemTime> {
    std::fs::metadata(config_path()).and_then(|m| m.modified()).ok()
}

/// Reads the settings, writing the commented default file on first run.
pub fn load_config() -> (Config, Option<String>) {
    let file = config_path();
    if !file.exists() {
        let _ = std::fs::write(&file, DEFAULT_TEXT);
    }
    match std::fs::read_to_string(&file) {
        Ok(text) => Config::parse(&text),
        Err(e) => (Config::default(), Some(e.to_string())),
    }
}

pub fn log_path() -> PathBuf {
    app_dir().join(if DEMO.load(Ordering::Relaxed) { "demo.log" } else { "log.txt" })
}

pub fn log(line: &str) {
    let path = log_path();
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&path, path.with_extension("old.txt"));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{} {}", signals::local_stamp(), line);
    }
}

fn state_path() -> PathBuf {
    app_dir().join("state.toml")
}

pub fn load_state() -> State {
    std::fs::read_to_string(state_path()).map(|text| State::parse(&text)).unwrap_or_default()
}

pub fn save_state(state: &State) {
    if !DEMO.load(Ordering::Relaxed) {
        let _ = std::fs::write(state_path(), state.to_text());
    }
}
