mod app;
mod icons;
mod modals;
mod palette;
mod prefetch;
mod terminal;
mod themes;
mod tools;
mod tree;
mod ui_icons;
mod ui_theme;
mod utilities;
mod view;
mod widgets;

use app::{LaunchOptions, QuickFm};
use clap::Parser;
use iced::Size;
use quickfm_core::{IpcCommand, expand_user_path, ipc_socket_path, try_send_ipc_command};
use std::path::PathBuf;

/// QuickFM — A modern, clean-room, blazing-fast Rust file manager
#[derive(Debug, Parser)]
#[command(name = "quickfm", version, about)]
struct Cli {
    /// Directories or URIs to open in tabs
    #[arg(value_name = "PATH")]
    paths: Vec<String>,

    /// Open a new window instead of reusing a running instance
    #[arg(long)]
    new_win: bool,

    /// Run in daemon mode (keeps IPC & FileManager1 listener active)
    #[arg(long)]
    daemon_mode: bool,

    /// Configuration & session profile name
    #[arg(long, value_name = "NAME")]
    profile: Option<String>,

    /// Open directly into the Find Files dialog
    #[arg(long)]
    find_files: bool,
}

fn main() -> iced::Result {
    let cli = Cli::parse();
    let resolved_paths: Vec<PathBuf> = cli.paths.iter().map(|p| expand_user_path(p)).collect();

    // Fast single-instance IPC forwarding (< 5 ms) unless --new-win or --daemon-mode is passed
    if !cli.new_win && !cli.daemon_mode {
        let sock = ipc_socket_path(cli.profile.as_deref());
        let cmd = if cli.find_files {
            let root = resolved_paths
                .first()
                .cloned()
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("/"));
            IpcCommand::FindFiles(root)
        } else if !resolved_paths.is_empty() {
            IpcCommand::OpenPaths(resolved_paths.clone())
        } else {
            IpcCommand::FocusWindow
        };

        if try_send_ipc_command(&sock, &cmd) {
            return Ok(());
        }
    }

    let launch = LaunchOptions {
        initial_paths: resolved_paths,
        profile: cli.profile,
        open_find_files: cli.find_files,
        daemon_mode: cli.daemon_mode,
    };

    iced::application(
        move || QuickFm::boot_with_options(launch.clone()),
        QuickFm::update,
        QuickFm::view,
    )
    .title(QuickFm::title)
    .theme(QuickFm::theme)
    .subscription(QuickFm::subscription)
    .window_size(Size::new(1280.0, 800.0))
    .run()
}
