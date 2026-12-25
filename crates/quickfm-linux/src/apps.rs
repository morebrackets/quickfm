use quickfm_core::path_to_file_uri;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopApp {
    pub id: String,
    pub name: String,
    pub exec: String,
    pub icon: Option<String>,
    pub terminal: bool,
    pub mime_types: Vec<String>,
}

/// Scans installed `.desktop` applications off the UI thread.
pub fn discover_desktop_apps() -> Vec<DesktopApp> {
    #[cfg(unix)]
    {
        let locales = freedesktop_desktop_entry::get_languages_from_env();
        let mut apps = Vec::new();
        let mut seen = std::collections::HashSet::new();

        for entry in freedesktop_desktop_entry::desktop_entries(&locales) {
            if entry.no_display() || entry.hidden() {
                continue;
            }
            let Some(exec) = entry.exec() else {
                continue;
            };
            let id = format!("{}.desktop", entry.id());
            if !seen.insert(id.clone()) {
                continue;
            }
            let name = entry
                .name(&locales)
                .map(|c| c.into_owned())
                .unwrap_or_else(|| entry.id().to_string());
            let icon = entry.icon().map(ToString::to_string);
            let mime_types = entry
                .mime_type()
                .map(|list| list.into_iter().map(ToString::to_string).collect())
                .unwrap_or_default();

            apps.push(DesktopApp {
                id,
                name,
                exec: exec.to_string(),
                icon,
                terminal: entry.terminal(),
                mime_types,
            });
        }

        apps.sort_by_key(|a| a.name.to_lowercase());
        apps
    }

    #[cfg(not(unix))]
    {
        Vec::new()
    }
}

/// Returns desktop apps that declare support for `mime` (exact match or wildcard `major/*`).
pub fn apps_for_mime<'a>(apps: &'a [DesktopApp], mime: &str) -> Vec<&'a DesktopApp> {
    let major_wild = mime.split_once('/').map(|(m, _)| format!("{m}/*"));
    let mut exact = Vec::new();
    let mut wildcard = Vec::new();

    for app in apps {
        if app.mime_types.iter().any(|m| m.eq_ignore_ascii_case(mime)) {
            exact.push(app);
        } else if let Some(ref w) = major_wild
            && app.mime_types.iter().any(|m| m.eq_ignore_ascii_case(w))
        {
            wildcard.push(app);
        }
    }

    exact.extend(wildcard);
    exact
}

/// Reads the default `.desktop` app ID for `mime` from `~/.config/mimeapps.list`.
pub fn default_app_for_mime(mime: &str) -> Option<String> {
    let path = mimeapps_path()?;
    let content = std::fs::read_to_string(path).ok()?;
    parse_default_app_for_mime(&content, mime)
}

pub fn parse_default_app_for_mime(content: &str, mime: &str) -> Option<String> {
    let mut in_default = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_default = trimmed == "[Default Applications]";
            continue;
        }
        if !in_default || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == mime
        {
            let first = v.split(';').map(str::trim).find(|s| !s.is_empty())?;
            return Some(first.to_string());
        }
    }
    None
}

/// Sets the default `.desktop` application for `mime` in `~/.config/mimeapps.list`.
pub fn set_default_app_for_mime(mime: &str, desktop_id: &str) -> Result<(), std::io::Error> {
    let Some(path) = mimeapps_path() else {
        return Ok(());
    };
    set_default_app_in_file(&path, mime, desktop_id)
}

pub fn set_default_app_in_file(
    path: &Path,
    mime: &str,
    desktop_id: &str,
) -> Result<(), std::io::Error> {
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let updated = update_mimeapps_content(&existing, mime, desktop_id);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, updated)
}

pub fn update_mimeapps_content(existing: &str, mime: &str, desktop_id: &str) -> String {
    let mut lines: Vec<String> = existing.lines().map(ToString::to_string).collect();
    let mut section_start: Option<usize> = None;
    let mut section_end: usize = lines.len();
    let mut replaced = false;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if trimmed == "[Default Applications]" {
                section_start = Some(idx);
            } else if section_start.is_some() {
                section_end = idx;
                break;
            }
        }
    }

    if let Some(start) = section_start {
        for line in &mut lines[(start + 1)..section_end] {
            if let Some((k, _)) = line.split_once('=')
                && k.trim() == mime
            {
                *line = format!("{mime}={desktop_id}");
                replaced = true;
                break;
            }
        }
        if !replaced {
            lines.insert(section_end, format!("{mime}={desktop_id}"));
        }
    } else {
        if !lines.is_empty() && !lines.last().is_some_and(String::is_empty) {
            lines.push(String::new());
        }
        lines.push("[Default Applications]".to_string());
        lines.push(format!("{mime}={desktop_id}"));
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Expands Freedesktop `.desktop` `Exec=` field codes (`%f`, `%F`, `%u`, `%U`, etc.) into argv.
pub fn expand_desktop_exec(exec: &str, paths: &[PathBuf]) -> Vec<String> {
    let tokens = split_exec_tokens(exec);
    let mut argv = Vec::new();
    let mut used_paths = false;

    for token in tokens {
        match token.as_str() {
            "%f" => {
                if let Some(first) = paths.first() {
                    argv.push(first.display().to_string());
                }
                used_paths = true;
            }
            "%F" => {
                for p in paths {
                    argv.push(p.display().to_string());
                }
                used_paths = true;
            }
            "%u" => {
                if let Some(first) = paths.first() {
                    argv.push(path_to_file_uri(first));
                }
                used_paths = true;
            }
            "%U" => {
                for p in paths {
                    argv.push(path_to_file_uri(p));
                }
                used_paths = true;
            }
            "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
            other => {
                let cleaned = other.replace("%%", "%");
                if !cleaned.is_empty() {
                    argv.push(cleaned);
                }
            }
        }
    }

    if !used_paths {
        for p in paths {
            argv.push(p.display().to_string());
        }
    }

    argv
}

/// Launches a desktop application with the given target paths.
pub fn launch_desktop_app(app: &DesktopApp, paths: &[PathBuf]) -> Result<(), String> {
    let argv = expand_desktop_exec(&app.exec, paths);
    let Some((program, args)) = argv.split_first() else {
        return Err("Desktop entry has empty Exec command".to_string());
    };

    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to launch '{}': {e}", app.name))?;
    Ok(())
}

fn split_exec_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escape = false;

    for ch in raw.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escape = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn mimeapps_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("mimeapps.list"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_desktop_exec_field_codes() {
        let paths = vec![
            PathBuf::from("/tmp/a.txt"),
            PathBuf::from("/tmp/my file.txt"),
        ];
        let argv = expand_desktop_exec("code --reuse-window %F", &paths);
        assert_eq!(
            argv,
            vec!["code", "--reuse-window", "/tmp/a.txt", "/tmp/my file.txt"]
        );

        let uri_argv = expand_desktop_exec("firefox %u", &paths);
        assert_eq!(uri_argv, vec!["firefox", "file:///tmp/a.txt"]);
    }

    #[test]
    fn reads_and_updates_mimeapps_list() {
        let initial = "[Added Associations]\ntext/plain=vim.desktop;\n";
        let updated =
            update_mimeapps_content(initial, "text/plain", "org.gnome.TextEditor.desktop");
        assert_eq!(
            parse_default_app_for_mime(&updated, "text/plain").as_deref(),
            Some("org.gnome.TextEditor.desktop")
        );

        let updated2 = update_mimeapps_content(&updated, "text/plain", "code.desktop");
        assert_eq!(
            parse_default_app_for_mime(&updated2, "text/plain").as_deref(),
            Some("code.desktop")
        );
    }
}
