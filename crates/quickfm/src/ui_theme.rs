use iced::widget::{button, container, progress_bar, rule, scrollable, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector};

/// Layered surface & semantic color tokens derived dynamically from any active `iced::Theme`.
#[derive(Debug, Clone, Copy)]
pub struct UiPalette {
    pub is_dark: bool,
    pub canvas: Color,
    pub sidebar: Color,
    pub header: Color,
    pub elevated: Color,
    pub input_bg: Color,
    pub track_bg: Color,
    pub hover: Color,
    pub pressed: Color,
    pub row_alt: Color,
    pub border_subtle: Color,
    pub border_strong: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_soft: Color,
    pub accent_border: Color,
    pub danger: Color,
    pub danger_hover: Color,
    pub danger_soft: Color,
}

impl UiPalette {
    pub fn from_theme(theme: &Theme) -> Self {
        let p = theme.palette();
        let luma = 0.2126 * p.background.r + 0.7152 * p.background.g + 0.0722 * p.background.b;
        let is_dark = luma < 0.45;
        let is_high_contrast =
            is_dark && p.background.r < 0.02 && p.background.g < 0.02 && p.background.b < 0.02;

        if is_dark {
            let canvas = p.background;
            let sidebar = if is_high_contrast {
                Color::from_rgb8(10, 10, 12)
            } else {
                shift_color(canvas, -0.028)
            };
            let header = if is_high_contrast {
                Color::from_rgb8(16, 16, 20)
            } else {
                shift_color(canvas, 0.026)
            };
            let elevated = if is_high_contrast {
                Color::from_rgb8(22, 22, 26)
            } else {
                shift_color(canvas, 0.055)
            };
            let input_bg = if is_high_contrast {
                Color::from_rgb8(18, 18, 22)
            } else {
                shift_color(canvas, -0.020)
            };
            let track_bg = if is_high_contrast {
                Color::from_rgb8(24, 24, 28)
            } else {
                shift_color(canvas, -0.032)
            };

            Self {
                is_dark: true,
                canvas,
                sidebar,
                header,
                elevated,
                input_bg,
                track_bg,
                hover: Color::from_rgba(1.0, 1.0, 1.0, 0.065),
                pressed: Color::from_rgba(1.0, 1.0, 1.0, 0.11),
                row_alt: Color::from_rgba(1.0, 1.0, 1.0, 0.016),
                border_subtle: Color::from_rgba(
                    1.0,
                    1.0,
                    1.0,
                    if is_high_contrast { 0.26 } else { 0.075 },
                ),
                border_strong: Color::from_rgba(
                    1.0,
                    1.0,
                    1.0,
                    if is_high_contrast { 0.45 } else { 0.14 },
                ),
                text_primary: p.text,
                text_secondary: with_alpha(p.text, if is_high_contrast { 0.86 } else { 0.68 }),
                text_muted: with_alpha(p.text, if is_high_contrast { 0.72 } else { 0.46 }),
                accent: p.primary,
                accent_hover: shift_color(p.primary, 0.07),
                accent_soft: with_alpha(p.primary, 0.22),
                accent_border: with_alpha(p.primary, 0.58),
                danger: p.danger,
                danger_hover: shift_color(p.danger, 0.07),
                danger_soft: with_alpha(p.danger, 0.18),
            }
        } else {
            let canvas = Color::WHITE;
            let sidebar = shift_color(p.background, -0.030);
            let header = p.background;
            let elevated = Color::WHITE;
            let input_bg = Color::from_rgba(0.0, 0.0, 0.0, 0.045);
            let track_bg = Color::from_rgba(0.0, 0.0, 0.0, 0.055);

            Self {
                is_dark: false,
                canvas,
                sidebar,
                header,
                elevated,
                input_bg,
                track_bg,
                hover: Color::from_rgba(0.0, 0.0, 0.0, 0.048),
                pressed: Color::from_rgba(0.0, 0.0, 0.0, 0.085),
                row_alt: Color::from_rgba(0.0, 0.0, 0.0, 0.015),
                border_subtle: Color::from_rgba(0.0, 0.0, 0.0, 0.08),
                border_strong: Color::from_rgba(0.0, 0.0, 0.0, 0.15),
                text_primary: p.text,
                text_secondary: with_alpha(p.text, 0.65),
                text_muted: with_alpha(p.text, 0.48),
                accent: p.primary,
                accent_hover: shift_color(p.primary, -0.06),
                accent_soft: with_alpha(p.primary, 0.14),
                accent_border: with_alpha(p.primary, 0.50),
                danger: p.danger,
                danger_hover: shift_color(p.danger, -0.06),
                danger_soft: with_alpha(p.danger, 0.12),
            }
        }
    }
}

#[inline]
fn shift_color(c: Color, delta: f32) -> Color {
    Color {
        r: (c.r + delta).clamp(0.0, 1.0),
        g: (c.g + delta).clamp(0.0, 1.0),
        b: (c.b + delta).clamp(0.0, 1.0),
        a: c.a,
    }
}

#[inline]
pub fn with_alpha(c: Color, alpha: f32) -> Color {
    Color { a: alpha, ..c }
}

/// Returns crisp white or near-black foreground guaranteed to read sharply on `bg`.
#[inline]
pub fn contrast_on(bg: Color) -> Color {
    let luma = 0.2126 * bg.r + 0.7152 * bg.g + 0.0722 * bg.b;
    if luma > 0.62 {
        Color::from_rgb8(18, 20, 24)
    } else {
        Color::WHITE
    }
}

// ---------- Container Surface Styles ----------

pub fn header_bar(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.header)),
        text_color: Some(pal.text_primary),
        ..Default::default()
    }
}

pub fn sidebar_surface(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.sidebar)),
        text_color: Some(pal.text_primary),
        ..Default::default()
    }
}

pub fn canvas_surface(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.canvas)),
        text_color: Some(pal.text_primary),
        ..Default::default()
    }
}

pub fn tab_strip_surface(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    let bg = if pal.is_dark {
        shift_color(pal.canvas, 0.012)
    } else {
        shift_color(pal.header, -0.012)
    };
    container::Style {
        background: Some(Background::Color(bg)),
        text_color: Some(pal.text_primary),
        ..Default::default()
    }
}

pub fn status_bar_surface(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.sidebar)),
        text_color: Some(pal.text_secondary),
        ..Default::default()
    }
}

pub fn segmented_track(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.track_bg)),
        border: Border {
            color: pal.border_subtle,
            width: 1.0,
            radius: 9.0.into(),
        },
        ..Default::default()
    }
}

pub fn breadcrumb_bar(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.input_bg)),
        border: Border {
            color: pal.border_subtle,
            width: 1.0,
            radius: 9.0.into(),
        },
        ..Default::default()
    }
}

pub fn search_bar_box(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.input_bg)),
        border: Border {
            color: pal.border_subtle,
            width: 1.0,
            radius: 9.0.into(),
        },
        ..Default::default()
    }
}

pub fn badge_pill(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.accent_soft)),
        text_color: Some(pal.text_primary),
        border: Border {
            color: pal.accent_border,
            width: 1.0,
            radius: 999.0.into(),
        },
        ..Default::default()
    }
}

pub fn neutral_pill(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.hover)),
        text_color: Some(pal.text_secondary),
        border: Border {
            color: pal.border_subtle,
            width: 1.0,
            radius: 999.0.into(),
        },
        ..Default::default()
    }
}

pub fn card_popover(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.elevated)),
        text_color: Some(pal.text_primary),
        border: Border {
            color: pal.border_strong,
            width: 1.0,
            radius: 12.0.into(),
        },
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, if pal.is_dark { 0.48 } else { 0.16 }),
            offset: Vector::new(0.0, 8.0),
            blur_radius: 26.0,
        },
        ..Default::default()
    }
}

pub fn inspector_card(theme: &Theme) -> container::Style {
    let pal = UiPalette::from_theme(theme);
    container::Style {
        background: Some(Background::Color(pal.sidebar)),
        text_color: Some(pal.text_primary),
        ..Default::default()
    }
}

// ---------- Divider & Progress Styles ----------

pub fn hairline_rule(theme: &Theme) -> rule::Style {
    let pal = UiPalette::from_theme(theme);
    rule::Style {
        color: pal.border_subtle,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

pub fn drive_progress(theme: &Theme) -> progress_bar::Style {
    let pal = UiPalette::from_theme(theme);
    progress_bar::Style {
        background: Background::Color(pal.track_bg),
        bar: Background::Color(pal.accent),
        border: Border {
            radius: 999.0.into(),
            ..Default::default()
        },
    }
}

// ---------- Input Styles ----------

pub fn pill_input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let pal = UiPalette::from_theme(theme);
    let border_color = match status {
        text_input::Status::Focused { .. } => pal.accent,
        text_input::Status::Hovered => pal.border_strong,
        _ => pal.border_subtle,
    };
    text_input::Style {
        background: Background::Color(pal.input_bg),
        border: Border {
            color: border_color,
            width: if matches!(status, text_input::Status::Focused { .. }) {
                1.5
            } else {
                1.0
            },
            radius: 8.0.into(),
        },
        icon: pal.text_muted,
        placeholder: pal.text_muted,
        value: pal.text_primary,
        selection: pal.accent_soft,
    }
}

pub fn borderless_input(theme: &Theme, _status: text_input::Status) -> text_input::Style {
    let pal = UiPalette::from_theme(theme);
    text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: pal.text_muted,
        placeholder: pal.text_muted,
        value: pal.text_primary,
        selection: pal.accent_soft,
    }
}

// ---------- Button Styles ----------

pub fn icon_btn(theme: &Theme, status: button::Status, active: bool) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    let (bg, border_color, text_color) = if active {
        let bg = match status {
            button::Status::Hovered => with_alpha(pal.accent, 0.28),
            button::Status::Pressed => with_alpha(pal.accent, 0.34),
            _ => pal.accent_soft,
        };
        (
            Some(Background::Color(bg)),
            pal.accent_border,
            pal.text_primary,
        )
    } else {
        match status {
            button::Status::Disabled => (None, Color::TRANSPARENT, pal.text_muted),
            button::Status::Hovered => (
                Some(Background::Color(pal.hover)),
                Color::TRANSPARENT,
                pal.text_primary,
            ),
            button::Status::Pressed => (
                Some(Background::Color(pal.pressed)),
                Color::TRANSPARENT,
                pal.text_primary,
            ),
            button::Status::Active => (None, Color::TRANSPARENT, pal.text_secondary),
        }
    };
    button::Style {
        background: bg,
        text_color,
        border: Border {
            color: border_color,
            width: if active { 1.0 } else { 0.0 },
            radius: 7.0.into(),
        },
        ..Default::default()
    }
}

pub fn seg_btn(theme: &Theme, status: button::Status, active: bool) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    if active {
        let bg = if pal.is_dark {
            shift_color(pal.elevated, 0.05)
        } else {
            Color::WHITE
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: pal.text_primary,
            border: Border {
                color: pal.border_strong,
                width: 1.0,
                radius: 6.5.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, if pal.is_dark { 0.28 } else { 0.08 }),
                offset: Vector::new(0.0, 1.0),
                blur_radius: 3.0,
            },
            ..Default::default()
        }
    } else {
        let bg = match status {
            button::Status::Hovered => Some(Background::Color(pal.hover)),
            button::Status::Pressed => Some(Background::Color(pal.pressed)),
            _ => None,
        };
        button::Style {
            background: bg,
            text_color: match status {
                button::Status::Disabled => pal.text_muted,
                button::Status::Hovered => pal.text_primary,
                _ => pal.text_secondary,
            },
            border: Border {
                radius: 6.5.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn crumb_btn(theme: &Theme, status: button::Status, is_last: bool) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    let bg = match status {
        button::Status::Hovered => Some(Background::Color(pal.hover)),
        button::Status::Pressed => Some(Background::Color(pal.pressed)),
        _ => None,
    };
    button::Style {
        background: bg,
        text_color: if is_last || matches!(status, button::Status::Hovered) {
            pal.text_primary
        } else {
            pal.text_secondary
        },
        border: Border {
            radius: 6.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn sidebar_row_btn(theme: &Theme, status: button::Status, active: bool) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    if active {
        button::Style {
            background: Some(Background::Color(match status {
                button::Status::Hovered => with_alpha(pal.accent, 0.27),
                _ => pal.accent_soft,
            })),
            text_color: pal.text_primary,
            border: Border {
                color: pal.accent_border,
                width: 1.0,
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    } else {
        let bg = match status {
            button::Status::Hovered => Some(Background::Color(pal.hover)),
            button::Status::Pressed => Some(Background::Color(pal.pressed)),
            _ => None,
        };
        button::Style {
            background: bg,
            text_color: pal.text_primary,
            border: Border {
                radius: 7.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn file_row_btn(
    theme: &Theme,
    status: button::Status,
    selected: bool,
    is_cursor: bool,
    alt: bool,
) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    if selected {
        button::Style {
            background: Some(Background::Color(match status {
                button::Status::Hovered => with_alpha(pal.accent, 0.28),
                _ => pal.accent_soft,
            })),
            text_color: pal.text_primary,
            border: Border {
                color: pal.accent_border,
                width: 1.0,
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    } else {
        let bg = match status {
            button::Status::Hovered => Some(Background::Color(pal.hover)),
            button::Status::Pressed => Some(Background::Color(pal.pressed)),
            _ if alt => Some(Background::Color(pal.row_alt)),
            _ => None,
        };
        button::Style {
            background: bg,
            text_color: pal.text_primary,
            border: Border {
                color: if is_cursor {
                    pal.border_strong
                } else {
                    Color::TRANSPARENT
                },
                width: if is_cursor { 1.0 } else { 0.0 },
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn file_card_btn(theme: &Theme, status: button::Status, selected: bool) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    if selected {
        button::Style {
            background: Some(Background::Color(match status {
                button::Status::Hovered => with_alpha(pal.accent, 0.26),
                _ => pal.accent_soft,
            })),
            text_color: pal.text_primary,
            border: Border {
                color: pal.accent_border,
                width: 1.5,
                radius: 10.0.into(),
            },
            ..Default::default()
        }
    } else {
        let bg = match status {
            button::Status::Hovered => Some(Background::Color(pal.hover)),
            button::Status::Pressed => Some(Background::Color(pal.pressed)),
            _ => None,
        };
        button::Style {
            background: bg,
            text_color: pal.text_primary,
            border: Border {
                color: match status {
                    button::Status::Hovered => pal.border_subtle,
                    _ => Color::TRANSPARENT,
                },
                width: 1.0,
                radius: 10.0.into(),
            },
            ..Default::default()
        }
    }
}

pub fn tab_btn(
    theme: &Theme,
    status: button::Status,
    active: bool,
    active_pane: bool,
) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    if active && active_pane {
        button::Style {
            background: Some(Background::Color(pal.elevated)),
            text_color: pal.text_primary,
            border: Border {
                color: pal.accent_border,
                width: 1.0,
                radius: 7.0.into(),
            },
            shadow: Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, if pal.is_dark { 0.22 } else { 0.06 }),
                offset: Vector::new(0.0, 1.0),
                blur_radius: 4.0,
            },
            ..Default::default()
        }
    } else if active {
        button::Style {
            background: Some(Background::Color(pal.hover)),
            text_color: pal.text_primary,
            border: Border {
                color: pal.border_subtle,
                width: 1.0,
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    } else {
        let bg = match status {
            button::Status::Hovered => Some(Background::Color(pal.hover)),
            button::Status::Pressed => Some(Background::Color(pal.pressed)),
            _ => None,
        };
        button::Style {
            background: bg,
            text_color: match status {
                button::Status::Hovered => pal.text_primary,
                _ => pal.text_secondary,
            },
            border: Border {
                radius: 7.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
}

pub fn col_header_btn(theme: &Theme, status: button::Status, active: bool) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    button::Style {
        background: match status {
            button::Status::Hovered => Some(Background::Color(pal.hover)),
            _ => None,
        },
        text_color: if active || matches!(status, button::Status::Hovered) {
            pal.text_primary
        } else {
            pal.text_muted
        },
        border: Border {
            radius: 5.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn menu_row_btn(theme: &Theme, status: button::Status, danger: bool) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    let bg = match status {
        button::Status::Hovered => Some(Background::Color(if danger {
            pal.danger_soft
        } else {
            pal.hover
        })),
        button::Status::Pressed => Some(Background::Color(if danger {
            with_alpha(pal.danger, 0.28)
        } else {
            pal.pressed
        })),
        _ => None,
    };
    button::Style {
        background: bg,
        text_color: if danger { pal.danger } else { pal.text_primary },
        border: Border {
            radius: 6.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn primary_cta_btn(theme: &Theme, status: button::Status) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    let bg = match status {
        button::Status::Hovered => pal.accent_hover,
        button::Status::Pressed => shift_color(pal.accent, -0.05),
        button::Status::Disabled => with_alpha(pal.accent, 0.4),
        button::Status::Active => pal.accent,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: contrast_on(bg),
        border: Border {
            radius: 8.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn secondary_cta_btn(theme: &Theme, status: button::Status) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    let bg = match status {
        button::Status::Hovered => pal.pressed,
        button::Status::Pressed => with_alpha(pal.text_primary, 0.14),
        _ => pal.hover,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: match status {
            button::Status::Disabled => pal.text_muted,
            _ => pal.text_primary,
        },
        border: Border {
            color: pal.border_subtle,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

pub fn danger_cta_btn(theme: &Theme, status: button::Status) -> button::Style {
    let pal = UiPalette::from_theme(theme);
    let bg = match status {
        button::Status::Hovered => pal.danger_hover,
        button::Status::Pressed => shift_color(pal.danger, -0.05),
        button::Status::Disabled => with_alpha(pal.danger, 0.4),
        button::Status::Active => pal.danger,
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: contrast_on(bg),
        border: Border {
            radius: 8.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn slim_scrollable(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let pal = UiPalette::from_theme(theme);
    let (scroller_alpha, is_hovered) = match status {
        scrollable::Status::Dragged { .. } => (0.48, true),
        scrollable::Status::Hovered {
            is_vertical_scrollbar_hovered: true,
            ..
        }
        | scrollable::Status::Hovered {
            is_horizontal_scrollbar_hovered: true,
            ..
        } => (0.36, true),
        scrollable::Status::Hovered { .. } => (0.20, false),
        scrollable::Status::Active { .. } => (0.12, false),
    };
    let thumb_base = if pal.is_dark {
        Color::WHITE
    } else {
        Color::BLACK
    };
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: Background::Color(with_alpha(thumb_base, scroller_alpha)),
            border: Border {
                radius: 999.0.into(),
                color: if is_hovered {
                    pal.border_subtle
                } else {
                    Color::TRANSPARENT
                },
                width: 0.0,
            },
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(pal.elevated),
            border: Border {
                color: pal.border_strong,
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
            icon: pal.text_primary,
        },
    }
}
