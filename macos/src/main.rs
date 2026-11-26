#[cfg(any(target_os = "macos", test))]
mod model;
#[cfg(target_os = "macos")]
mod ui;

#[cfg(target_os = "macos")]
fn main() {
    ui::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("Screen Blocker for macOS must be run on a Mac.");
    std::process::exit(1);
}
