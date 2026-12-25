use quickfm_core::{config_dir, glob_match};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomAction {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub tooltip: Option<String>,
    pub command: String,
    #[serde(default)]
    pub mime_filters: Vec<String>,
    #[serde(default)]
    pub glob_filters: Vec<String>,
    #[serde(default)]
    pub only_dirs: bool,
    #[serde(default)]
    pub only_files: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct TomlActionsFile {
    #[serde(default)]
    action: Vec<CustomAction>,
}

/// Loads all custom actions from both DES-EMA `.desktop` files
/// (`~/.local/share/file-manager/actions/*.desktop`) and `~/.config/quickfm/actions.toml`.
pub fn load_custom_actions(profile: Option<&str>) -> Vec<CustomAction> {
    let mut actions = Vec::new();

    // 1. DES-EMA `.desktop` actions
    if let Some(data_dir) = dirs::data_local_dir() {
        let dir = data_dir.join("file-manager/actions");
        actions.extend(load_desktop_actions_in(&dir));
    }

    // 2. QuickFM TOML actions
    let toml_path = config_dir(profile).join("actions.toml");
    if let Ok(raw) = std::fs::read_to_string(&toml_path) {
        actions.extend(parse_toml_actions(&raw));
    }

    actions.sort_by_key(|a| a.name.to_lowercase());
    actions
}

pub fn load_desktop_actions_in(dir: &Path) -> Vec<CustomAction> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("desktop")
            && let Ok(raw) = std::fs::read_to_string(&path)
            && let Some(action) = parse_des_ema_desktop_action(&path, &raw)
        {
            out.push(action);
        }
    }
    out
}

/// Parses a DES-EMA `.desktop` file-manager action definition.
pub fn parse_des_ema_desktop_action(path: &Path, raw: &str) -> Option<CustomAction> {
    let mut section = String::new();
    let mut name = None;
    let mut tooltip = None;
    let mut exec = None;
    let mut mime_types = Vec::new();
    let mut basenames = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].to_string();
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();

        if section == "Desktop Entry" {
            match key {
                "Name" => name = Some(val.to_string()),
                "Tooltip" | "Comment" => tooltip = Some(val.to_string()),
                "Exec" => exec = Some(val.to_string()),
                "MimeTypes" => {
                    mime_types.extend(
                        val.split(';')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string),
                    );
                }
                "Basenames" => {
                    basenames.extend(
                        val.split(';')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string),
                    );
                }
                _ => {}
            }
        } else if section.starts_with("X-Action-Profile") {
            match key {
                "Exec" => exec = Some(val.to_string()),
                "MimeTypes" => {
                    mime_types.extend(
                        val.split(';')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string),
                    );
                }
                "Basenames" => {
                    basenames.extend(
                        val.split(';')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToString::to_string),
                    );
                }
                _ => {}
            }
        }
    }

    let id = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "action".to_string());

    let only_dirs = !mime_types.is_empty() && mime_types.iter().all(|m| m == "inode/directory");

    Some(CustomAction {
        id,
        name: name?,
        tooltip,
        command: exec?,
        mime_filters: mime_types,
        glob_filters: basenames,
        only_dirs,
        only_files: false,
    })
}

pub fn parse_toml_actions(raw: &str) -> Vec<CustomAction> {
    toml::from_str::<TomlActionsFile>(raw)
        .map(|f| f.action)
        .unwrap_or_default()
}

/// Filters custom actions applicable to `target` with MIME type `mime`.
pub fn matching_actions<'a>(
    actions: &'a [CustomAction],
    target: &Path,
    is_dir: bool,
    mime: &str,
) -> Vec<&'a CustomAction> {
    let base_name = target
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    actions
        .iter()
        .filter(|act| {
            if act.only_dirs && !is_dir {
                return false;
            }
            if act.only_files && is_dir {
                return false;
            }
            if !act.mime_filters.is_empty() {
                let mime_ok = act.mime_filters.iter().any(|f| {
                    f == "*"
                        || f == "*/*"
                        || f.eq_ignore_ascii_case(mime)
                        || f.strip_suffix("/*").is_some_and(|major| {
                            mime.to_ascii_lowercase()
                                .starts_with(&format!("{}/", major.to_ascii_lowercase()))
                        })
                });
                if !mime_ok {
                    return false;
                }
            }
            if !act.glob_filters.is_empty() {
                let glob_ok = act
                    .glob_filters
                    .iter()
                    .any(|g| glob_match(&g.to_lowercase(), &base_name));
                if !glob_ok {
                    return false;
                }
            }
            true
        })
        .collect()
}

/// Expands DES-EMA placeholders (`%f`, `%F`, `%d`, `%b`, `%w`, `%x`) in a shell command.
pub fn expand_action_command(template: &str, targets: &[PathBuf], current_dir: &Path) -> String {
    let first = targets.first().map(PathBuf::as_path).unwrap_or(current_dir);
    let first_str = shell_quote(&first.display().to_string());
    let all_str = targets
        .iter()
        .map(|p| shell_quote(&p.display().to_string()))
        .collect::<Vec<_>>()
        .join(" ");
    let dir_str = shell_quote(&current_dir.display().to_string());
    let base = first
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = first
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = first
        .extension()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    template
        .replace("%F", &all_str)
        .replace("%f", &first_str)
        .replace("%d", &dir_str)
        .replace("%b", &shell_quote(&base))
        .replace("%w", &shell_quote(&stem))
        .replace("%x", &shell_quote(&ext))
}

/// Executes a custom action asynchronously via `sh -c`.
pub fn run_custom_action(
    action: &CustomAction,
    targets: &[PathBuf],
    current_dir: &Path,
) -> Result<(), String> {
    let expanded = expand_action_command(&action.command, targets, current_dir);
    #[cfg(unix)]
    let res = Command::new("sh")
        .arg("-c")
        .arg(&expanded)
        .current_dir(current_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    #[cfg(windows)]
    let res = Command::new("cmd")
        .args(["/C", &expanded])
        .current_dir(current_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    res.map(|_| ())
        .map_err(|e| format!("Failed to run action '{}': {e}", action.name))
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_des_ema_desktop_and_toml_custom_actions() {
        let desktop = "\
[Desktop Entry]
Type=Action
Name=Optimize PNG
Tooltip=Compress PNG images losslessly
Profiles=profile-zero;

[X-Action-Profile profile-zero]
MimeTypes=image/png;
Basenames=*.png;
Exec=optipng -o2 %F
";
        let act = parse_des_ema_desktop_action(Path::new("optipng.desktop"), desktop).unwrap();
        assert_eq!(act.name, "Optimize PNG");
        assert_eq!(act.command, "optipng -o2 %F");
        assert_eq!(act.mime_filters, vec!["image/png"]);
        assert_eq!(act.glob_filters, vec!["*.png"]);

        let matched = matching_actions(
            std::slice::from_ref(&act),
            Path::new("/tmp/photo.png"),
            false,
            "image/png",
        );
        assert_eq!(matched.len(), 1);

        let expanded = expand_action_command(
            &act.command,
            &[PathBuf::from("/tmp/my photo.png")],
            Path::new("/tmp"),
        );
        assert_eq!(expanded, "optipng -o2 '/tmp/my photo.png'");

        let toml_raw = r#"
[[action]]
id = "open-code"
name = "Open in VS Code"
command = "code %d"
only_dirs = true
"#;
        let toml_acts = parse_toml_actions(toml_raw);
        assert_eq!(toml_acts.len(), 1);
        assert!(toml_acts[0].only_dirs);
    }
}
