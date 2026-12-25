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
mod wayland_activation;
mod widgets;

use app::{LaunchOptions, QuickFm};
use clap::Parser;
use iced::{Size, window};
use quickfm_core::{IpcCommand, ipc_socket_path, state_dir, try_send_ipc_command};
use quickfm_linux::{load_chooser_request, run_file_chooser_portal_daemon};
use quickfm_vfs::Location;
use std::io::Write;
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

    /// Run headless XDG FileChooser portal backend (`org.freedesktop.impl.portal.desktop.quickfm`)
    #[arg(long)]
    portal: bool,

    /// Internal: launch in File Chooser dialog mode using request TOML file
    #[arg(long, value_name = "FILE", hide = true)]
    chooser_request: Option<PathBuf>,

    /// Internal: path to write File Chooser response TOML file
    #[arg(long, value_name = "FILE", hide = true)]
    chooser_response: Option<PathBuf>,

    /// Internal: capture a window screenshot PNG after initial render and exit
    #[arg(long, value_name = "PNG", hide = true)]
    screenshot: Option<PathBuf>,
}

fn main() -> iced::Result {
    let cli = Cli::parse();

    // Headless XDG Desktop Portal FileChooser backend (zero GUI overhead when idle)
    if cli.portal {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("quickfm"));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create portal tokio runtime");
        if let Err(err) = rt.block_on(run_file_chooser_portal_daemon(exe)) {
            eprintln!("quickfm portal error: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    install_launch_diagnostics(cli.profile.as_deref());
    let activation_token = wayland_activation::env_activation_token();

    // Dedicated Open / Save File Chooser window invoked by the XDG portal backend
    if let (Some(req_path), Some(resp_path)) = (cli.chooser_request, cli.chooser_response) {
        let req = match load_chooser_request(&req_path) {
            Ok(r) => r,
            Err(err) => {
                eprintln!("quickfm chooser error: {err}");
                std::process::exit(1);
            }
        };
        let launch = LaunchOptions {
            initial_paths: vec![req.initial_directory()],
            profile: cli.profile,
            open_find_files: false,
            daemon_mode: false,
            chooser: Some((req, resp_path)),
            activation_token,
            screenshot_out: None,
        };
        return iced::application(
            move || QuickFm::boot_with_options(launch.clone()),
            QuickFm::update,
            QuickFm::view,
        )
        .title(QuickFm::title)
        .theme(QuickFm::theme)
        .subscription(QuickFm::subscription)
        .window(quickfm_window_settings(Size::new(1060.0, 680.0)))
        .run();
    }

    let resolved_paths: Vec<PathBuf> = cli.paths.iter().map(|p| resolve_cli_target(p)).collect();

    // Fast single-instance IPC forwarding (< 5 ms) unless --new-win, --daemon-mode, or --screenshot is passed
    if !cli.new_win && !cli.daemon_mode && cli.screenshot.is_none() {
        let sock = ipc_socket_path(cli.profile.as_deref());
        let base_cmd = if cli.find_files {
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
        let cmd = match activation_token.clone() {
            Some(token) => IpcCommand::WithToken {
                token,
                command: Box::new(base_cmd),
            },
            None => base_cmd,
        };

        if try_send_ipc_command(&sock, &cmd) {
            append_launch_log(
                cli.profile.as_deref(),
                &format!("forwarded via IPC: {cmd:?}"),
            );
            return Ok(());
        }
    }

    let profile_for_log = cli.profile.clone();
    let launch = LaunchOptions {
        initial_paths: resolved_paths,
        profile: cli.profile,
        open_find_files: cli.find_files,
        daemon_mode: cli.daemon_mode,
        chooser: None,
        activation_token,
        screenshot_out: cli.screenshot,
    };

    let res = iced::application(
        move || QuickFm::boot_with_options(launch.clone()),
        QuickFm::update,
        QuickFm::view,
    )
    .title(QuickFm::title)
    .theme(QuickFm::theme)
    .subscription(QuickFm::subscription)
    .window(quickfm_window_settings(Size::new(1280.0, 800.0)))
    .run();

    if let Err(ref err) = res {
        append_launch_log(profile_for_log.as_deref(), &format!("iced error: {err}"));
    }
    res
}

fn quickfm_window_settings(size: Size) -> window::Settings {
    let mut settings = window::Settings {
        size,
        ..window::Settings::default()
    };
    #[cfg(target_os = "linux")]
    {
        settings.platform_specific.application_id = "org.morebrackets.QuickFM".to_string();
    }
    settings
}

fn launch_log_path(profile: Option<&str>) -> PathBuf {
    state_dir(profile).join("last-launch.log")
}

fn install_launch_diagnostics(profile: Option<&str>) {
    let args: Vec<String> = std::env::args().collect();
    let log_path = launch_log_path(profile);
    if let Some(parent) = log_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(
        &log_path,
        format!(
            "pid={} args={:?} xdg_activation_token={} desktop_startup_id={}\n",
            std::process::id(),
            args,
            std::env::var_os("XDG_ACTIVATION_TOKEN").is_some(),
            std::env::var_os("DESKTOP_STARTUP_ID").is_some(),
        ),
    );
    let panic_path = log_path.clone();
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&panic_path)
        {
            let _ = writeln!(f, "PANIC: {info}");
        }
        prev_hook(info);
    }));
}

fn append_launch_log(profile: Option<&str>, line: &str) {
    let log_path = launch_log_path(profile);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Normalizes a CLI path or desktop URI (`trash:///`, `file:///...`, `sftp://...`,
/// relative paths, `~`) so both fresh launch and single-instance IPC preserve it.
fn resolve_cli_target(raw: &str) -> PathBuf {
    match Location::parse(raw) {
        Location::Local(p) => {
            if p.is_relative()
                && let Ok(cwd) = std::env::current_dir()
            {
                cwd.join(p)
            } else {
                p
            }
        }
        virtual_loc => PathBuf::from(virtual_loc.to_uri()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_trash_and_decodes_file_uris() {
        assert_eq!(resolve_cli_target("trash:///"), PathBuf::from("trash:///"));
        assert_eq!(resolve_cli_target("trash://"), PathBuf::from("trash:///"));
        assert_eq!(
            resolve_cli_target("file:///tmp/My%20Folder"),
            PathBuf::from("/tmp/My Folder")
        );
    }
}
