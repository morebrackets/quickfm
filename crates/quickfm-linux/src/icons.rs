use std::collections::HashMap;
use std::path::PathBuf;

const MAX_CACHE_ENTRIES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedIcon {
    Svg(PathBuf),
    Raster(PathBuf),
}

/// Resolves Freedesktop icon theme assets with a bounded in-memory cache.
pub struct IconResolver {
    theme_name: Option<String>,
    cache: HashMap<(String, u16), Option<ResolvedIcon>>,
}

impl Default for IconResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl IconResolver {
    pub fn new() -> Self {
        Self {
            theme_name: detect_icon_theme(),
            cache: HashMap::new(),
        }
    }

    pub fn theme_name(&self) -> Option<&str> {
        self.theme_name.as_deref()
    }

    /// Resolves the first existing icon among `candidates` at `size` px.
    pub fn resolve_any(&mut self, candidates: &[String], size: u16) -> Option<ResolvedIcon> {
        for name in candidates {
            if let Some(found) = self.resolve(name, size) {
                return Some(found);
            }
        }
        None
    }

    pub fn resolve(&mut self, icon_name: &str, size: u16) -> Option<ResolvedIcon> {
        let key = (icon_name.to_string(), size);
        if let Some(cached) = self.cache.get(&key) {
            return cached.clone();
        }

        if self.cache.len() >= MAX_CACHE_ENTRIES {
            self.cache.clear();
        }

        let resolved = lookup_system_icon(icon_name, size, self.theme_name.as_deref());
        self.cache.insert(key, resolved.clone());
        resolved
    }
}

fn lookup_system_icon(icon_name: &str, size: u16, theme: Option<&str>) -> Option<ResolvedIcon> {
    #[cfg(unix)]
    {
        let mut query = freedesktop_icons::lookup(icon_name)
            .with_size(size)
            .with_cache();
        if let Some(t) = theme {
            query = query.with_theme(t);
        }
        let path = query.find().or_else(|| {
            freedesktop_icons::lookup(icon_name)
                .with_size(size)
                .with_cache()
                .find()
        })?;

        let is_svg = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("svg"));

        Some(if is_svg {
            ResolvedIcon::Svg(path)
        } else {
            ResolvedIcon::Raster(path)
        })
    }

    #[cfg(not(unix))]
    {
        let _ = (icon_name, size, theme);
        None
    }
}

/// Detects the user's configured Linux icon theme from env, GTK3 settings, or KDE globals.
pub fn detect_icon_theme() -> Option<String> {
    if let Ok(env_theme) = std::env::var("GTK_ICON_THEME") {
        let trimmed = env_theme.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }

    if let Some(cfg) = dirs::config_dir() {
        let gtk3 = cfg.join("gtk-3.0/settings.ini");
        if let Ok(raw) = std::fs::read_to_string(gtk3)
            && let Some(theme) = parse_ini_key(&raw, "gtk-icon-theme-name")
        {
            return Some(theme);
        }

        let kde = cfg.join("kdeglobals");
        if let Ok(raw) = std::fs::read_to_string(kde)
            && let Some(theme) = parse_ini_key(&raw, "Theme")
        {
            return Some(theme);
        }
    }

    #[cfg(unix)]
    {
        let installed = freedesktop_icons::list_themes();
        for preferred in [
            "Adwaita",
            "Papirus",
            "Papirus-Dark",
            "breeze",
            "breeze-dark",
            "hicolor",
        ] {
            if let Some(found) = installed.iter().find(|t| t.eq_ignore_ascii_case(preferred)) {
                return Some(found.clone());
            }
        }
    }

    None
}

fn parse_ini_key(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.starts_with(';') || trimmed.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == key
        {
            let val = v.trim().trim_matches('"');
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gtk_settings_icon_theme() {
        let ini = "[Settings]\ngtk-theme-name=Adwaita-dark\ngtk-icon-theme-name=Papirus-Dark\n";
        assert_eq!(
            parse_ini_key(ini, "gtk-icon-theme-name").as_deref(),
            Some("Papirus-Dark")
        );
    }

    #[test]
    fn icon_resolver_caches_lookups() {
        let mut resolver = IconResolver::new();
        let _ = resolver.resolve("folder", 24);
        assert!(resolver.cache.contains_key(&("folder".to_string(), 24)));
    }
}
