use iced::theme::Palette;
use iced::{Color, Theme};
use quickfm_core::config_dir;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemePack {
    pub id: String,
    pub name: String,
    pub is_dark: bool,
    pub background: String,
    pub text: String,
    pub primary: String,
    pub success: String,
    pub warning: String,
    pub danger: String,
}

impl ThemePack {
    pub fn to_iced_theme(&self) -> Theme {
        let palette = Palette {
            background: parse_hex(&self.background).unwrap_or(Color::from_rgb8(30, 30, 34)),
            text: parse_hex(&self.text).unwrap_or(Color::WHITE),
            primary: parse_hex(&self.primary).unwrap_or(Color::from_rgb8(53, 132, 228)),
            success: parse_hex(&self.success).unwrap_or(Color::from_rgb8(51, 209, 122)),
            warning: parse_hex(&self.warning).unwrap_or(Color::from_rgb8(246, 211, 45)),
            danger: parse_hex(&self.danger).unwrap_or(Color::from_rgb8(224, 27, 36)),
        };
        Theme::custom(self.name.clone(), palette)
    }
}

/// Built-in QuickFM theme packs + any user-defined TOML themes under `~/.config/quickfm/themes/`.
pub fn load_all_themes(profile: Option<&str>) -> Vec<ThemePack> {
    let mut themes = builtin_themes();
    let dir = config_dir(profile).join("themes");
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("toml")
                && let Ok(raw) = std::fs::read_to_string(&path)
                && let Ok(pack) = parse_theme_toml(&raw)
            {
                themes.retain(|t| t.id != pack.id);
                themes.push(pack);
            }
        }
    }
    themes
}

pub fn parse_theme_toml(raw: &str) -> Result<ThemePack, toml::de::Error> {
    toml::from_str(raw)
}

pub fn builtin_themes() -> Vec<ThemePack> {
    vec![
        ThemePack {
            id: "adwaita-dark".into(),
            name: "Adwaita Dark".into(),
            is_dark: true,
            background: "#1d1f24".into(),
            text: "#f0f2f6".into(),
            primary: "#4a90e2".into(),
            success: "#3dd68c".into(),
            warning: "#f5c542".into(),
            danger: "#eb4d55".into(),
        },
        ThemePack {
            id: "adwaita-light".into(),
            name: "Adwaita Light".into(),
            is_dark: false,
            background: "#f6f7f9".into(),
            text: "#181a1f".into(),
            primary: "#2673d9".into(),
            success: "#239b63".into(),
            warning: "#d4940a".into(),
            danger: "#d12d3a".into(),
        },
        ThemePack {
            id: "catppuccin-mocha".into(),
            name: "Catppuccin Mocha".into(),
            is_dark: true,
            background: "#1e1e2e".into(),
            text: "#cdd6f4".into(),
            primary: "#89b4fa".into(),
            success: "#a6e3a1".into(),
            warning: "#f9e2af".into(),
            danger: "#f38ba8".into(),
        },
        ThemePack {
            id: "gruvbox-dark".into(),
            name: "Gruvbox Dark".into(),
            is_dark: true,
            background: "#282828".into(),
            text: "#ebdbb2".into(),
            primary: "#83a598".into(),
            success: "#b8bb26".into(),
            warning: "#fabd2f".into(),
            danger: "#fb4934".into(),
        },
        ThemePack {
            id: "tokyo-night".into(),
            name: "Tokyo Night".into(),
            is_dark: true,
            background: "#1a1b26".into(),
            text: "#c0caf5".into(),
            primary: "#7aa2f7".into(),
            success: "#9ece6a".into(),
            warning: "#e0af68".into(),
            danger: "#f7768e".into(),
        },
        ThemePack {
            id: "high-contrast".into(),
            name: "High Contrast".into(),
            is_dark: true,
            background: "#000000".into(),
            text: "#ffffff".into(),
            primary: "#00bfff".into(),
            success: "#00ff7f".into(),
            warning: "#ffd700".into(),
            danger: "#ff3333".into(),
        },
    ]
}

pub fn resolve_theme(themes: &[ThemePack], id: &str) -> ThemePack {
    themes
        .iter()
        .find(|t| t.id.eq_ignore_ascii_case(id))
        .cloned()
        .unwrap_or_else(|| builtin_themes().remove(0))
}

#[cfg(test)]
pub fn save_theme_pack(path: &Path, pack: &ThemePack) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if let Ok(body) = toml::to_string_pretty(pack) {
        std::fs::write(path, body)?;
    }
    Ok(())
}

pub fn parse_hex(hex: &str) -> Option<Color> {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&clean[0..2], 16).ok()?;
    let g = u8::from_str_radix(&clean[2..4], 16).ok()?;
    let b = u8::from_str_radix(&clean[4..6], 16).ok()?;
    Some(Color::from_rgb8(r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_builtin_and_custom_toml_themes() {
        let builtins = builtin_themes();
        assert!(builtins.len() >= 6);
        let tokyo = resolve_theme(&builtins, "tokyo-night");
        assert_eq!(tokyo.name, "Tokyo Night");
        assert!(tokyo.is_dark);

        let custom_toml = r##"
id = "solarized"
name = "Solarized Custom"
is_dark = true
background = "#002b36"
text = "#fdf6e3"
primary = "#268bd2"
success = "#859900"
warning = "#b58900"
danger = "#dc322f"
"##;
        let parsed = parse_theme_toml(custom_toml).unwrap();
        assert_eq!(parsed.id, "solarized");
        assert!(parse_hex(&parsed.background).is_some());

        let tmp = std::env::temp_dir().join("quickfm-theme-test.toml");
        save_theme_pack(&tmp, &parsed).unwrap();
        let raw = std::fs::read_to_string(&tmp).unwrap();
        assert_eq!(parse_theme_toml(&raw).unwrap().id, "solarized");
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn builtin_themes_meet_wcag_contrast_standards() {
        fn channel(v: f32) -> f32 {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        fn luminance(c: Color) -> f32 {
            0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
        }
        fn ratio(a: Color, b: Color) -> f32 {
            let (la, lb) = (luminance(a), luminance(b));
            let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
            (hi + 0.05) / (lo + 0.05)
        }

        let builtins = builtin_themes();
        for theme in &builtins {
            let bg = parse_hex(&theme.background).expect("valid bg hex");
            let fg = parse_hex(&theme.text).expect("valid fg hex");
            let r = ratio(bg, fg);
            assert!(
                r >= 7.0,
                "theme '{}' text contrast {:.2} should meet WCAG AAA (>= 7.0)",
                theme.id,
                r
            );
        }

        let hc = resolve_theme(&builtins, "high-contrast");
        let hc_bg = parse_hex(&hc.background).unwrap();
        let hc_fg = parse_hex(&hc.text).unwrap();
        let hc_primary = parse_hex(&hc.primary).unwrap();
        assert!(ratio(hc_bg, hc_fg) >= 20.0);
        assert!(ratio(hc_bg, hc_primary) >= 9.0);
    }
}
