#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod net;
#[cfg(windows)]
mod textview;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    // Notes which log was being read if a reader ever fails, so the next start can skip it.
    ttk_core::guard::install();
    // `--backup` refreshes the vault without showing anything, for scripts and schedulers.
    if std::env::args().any(|a| a == "--backup") {
        ttk_core::vault::sync();
        return;
    }
    unsafe { ui::run() }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The Transcript Toolkit window runs on Windows. On this system, use the `ttk` command.");
    std::process::exit(2);
}
