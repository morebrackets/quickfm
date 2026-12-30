mod app;
mod dnd;
mod icons;
mod modals;
mod palette;
mod preferences;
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
use quickfm_linux::{
    load_chooser_request, run_file_chooser_portal_daemon, run_file_manager1_daemon,
};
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

    /// Run headless org.freedesktop.FileManager1 D-Bus daemon (zero GUI overhead when idle)
    #[arg(long)]
    daemon_mode: bool,

    /// Configuration & session profile name
    #[arg(long, value_name = "NAME")]
    profile: Option<String>,

    /// Open directly into the Find Files dialog
    #[arg(long)]
    find_files: bool,

    /// Open the parent folder of PATH and select the target item(s)
    #[arg(long)]
    select: bool,

    /// Open the Properties dialog for PATH
    #[arg(long)]
    properties: bool,

    /// Run headless XDG FileChooser portal backend (`org.freedesktop.impl.portal.desktop.quickfm`)
    #[arg(long)]
    portal: bool,

    /// Set QuickFM as the current user's default file manager and Open/Save file chooser
    #[arg(long)]
    set_default: bool,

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

    if cli.set_default {
        if let Err(err) = set_as_default_user_handler() {
            eprintln!("quickfm --set-default error: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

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

    // Headless org.freedesktop.FileManager1 D-Bus daemon (zero GUI overhead when idle)
    if cli.daemon_mode {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("quickfm"));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("create filemanager1 daemon tokio runtime");
        if let Err(err) = rt.block_on(run_file_manager1_daemon(exe, cli.profile)) {
            eprintln!("quickfm daemon error: {err}");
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
            select_items: false,
            open_properties: false,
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

    // Fast single-instance IPC forwarding (< 5 ms) unless --new-win or --screenshot is passed
    if !cli.new_win && cli.screenshot.is_none() {
        let sock = ipc_socket_path(cli.profile.as_deref());
        let base_cmd = if cli.find_files {
            let root = resolved_paths
                .first()
                .cloned()
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("/"));
            IpcCommand::FindFiles(root)
        } else if cli.properties && !resolved_paths.is_empty() {
            IpcCommand::ShowItemProperties(resolved_paths.clone())
        } else if cli.select && !resolved_paths.is_empty() {
            IpcCommand::ShowItems(resolved_paths.clone())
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
        select_items: cli.select,
        open_properties: cli.properties,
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

fn set_as_default_user_handler() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot determine executable: {e}"))?;
    let exe_str = exe.to_string_lossy();
    let home = dirs::home_dir().ok_or_else(|| "cannot determine home directory".to_string())?;

    let dbus_dir = home.join(".local/share/dbus-1/services");
    let portal_cfg_dir = home.join(".config/xdg-desktop-portal");
    let env_dir = home.join(".config/environment.d");
    std::fs::create_dir_all(&dbus_dir).map_err(|e| format!("create dbus dir: {e}"))?;
    std::fs::create_dir_all(&portal_cfg_dir).map_err(|e| format!("create portal cfg dir: {e}"))?;
    std::fs::create_dir_all(&env_dir).map_err(|e| format!("create environment.d dir: {e}"))?;

    // 1. Default folder handler (`inode/directory`)
    let status = std::process::Command::new("xdg-mime")
        .args([
            "default",
            "org.morebrackets.QuickFM.desktop",
            "inode/directory",
        ])
        .status()
        .map_err(|e| format!("run xdg-mime: {e}"))?;
    if !status.success() {
        return Err(format!("xdg-mime exited with {status}"));
    }

    // 2. Session D-Bus activation for FileManager1 ("Show in Folder") and XDG FileChooser portal
    std::fs::write(
        dbus_dir.join("org.freedesktop.FileManager1.service"),
        format!(
            "[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec={exe_str} --daemon-mode\n"
        ),
    )
    .map_err(|e| format!("write FileManager1.service: {e}"))?;
    std::fs::write(
        dbus_dir.join("org.freedesktop.impl.portal.desktop.quickfm.service"),
        format!(
            "[D-BUS Service]\nName=org.freedesktop.impl.portal.desktop.quickfm\nExec={exe_str} --portal\n"
        ),
    )
    .map_err(|e| format!("write portal dbus service: {e}"))?;

    // 3. Portal preferences (use QuickFM for FileChooser, keep GNOME/GTK for everything else)
    let portals_conf = "[preferred]\ndefault=gnome;gtk;\norg.freedesktop.impl.portal.FileChooser=quickfm;gnome;gtk;\norg.freedesktop.impl.portal.Secret=gnome-keyring;\n";
    for file in ["portals.conf", "ubuntu-portals.conf", "gnome-portals.conf"] {
        std::fs::write(portal_cfg_dir.join(file), portals_conf)
            .map_err(|e| format!("write {file}: {e}"))?;
    }

    // 4. Hint GTK/Qt apps to route Open/Save dialogs through xdg-desktop-portal
    std::fs::write(
        env_dir.join("60-quickfm-portal.conf"),
        "GTK_USE_PORTAL=1\nQT_QPA_PLATFORMTHEME=xdgdesktopportal\n",
    )
    .map_err(|e| format!("write environment.d config: {e}"))?;

    let _ = std::process::Command::new("systemctl")
        .args([
            "--user",
            "set-environment",
            "GTK_USE_PORTAL=1",
            "QT_QPA_PLATFORMTHEME=xdgdesktopportal",
        ])
        .status();
    let _ = std::process::Command::new("systemctl")
        .args(["--user", "restart", "xdg-desktop-portal"])
        .status();

    println!("QuickFM configured as your default file manager and Open/Save file chooser.");
    println!("  Executable: {exe_str}");
    if !std::path::Path::new("/usr/share/xdg-desktop-portal/portals/quickfm.portal").exists() {
        println!(
            "  Note: /usr/share/xdg-desktop-portal/portals/quickfm.portal is not installed yet."
        );
        println!(
            "  If you built from source, install it with: sudo ./scripts/install.sh --portal-system"
        );
    }
    println!("  Tip: Log out and back in once so GTK/Qt/Chromium apps pick up GTK_USE_PORTAL=1.");
    Ok(())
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
