use iced::widget::overlay::menu;
use iced::widget::{button, container, pick_list};
use iced::{Background, Border, Color, Shadow, Theme};

pub fn bg() -> Color {
    Color::from_rgb8(0x0b, 0x0e, 0x12)
}

pub fn panel() -> Color {
    Color::from_rgb8(0x17, 0x1b, 0x22)
}

pub fn panel_alt() -> Color {
    Color::from_rgb8(0x1e, 0x23, 0x2c)
}

pub fn border() -> Color {
    Color::from_rgb8(0x2a, 0x31, 0x3d)
}

pub fn border_strong() -> Color {
    Color::from_rgb8(0x3a, 0x44, 0x53)
}

pub fn text_color() -> Color {
    Color::from_rgb8(0xe7, 0xea, 0xf0)
}

pub fn muted() -> Color {
    Color::from_rgb8(0x8d, 0x98, 0xa8)
}

pub fn accent() -> Color {
    Color::from_rgb8(0x6e, 0xa8, 0xfe)
}

pub fn accent_strong() -> Color {
    Color::from_rgb8(0x3f, 0x7c, 0xff)
}

pub fn danger() -> Color {
    Color::from_rgb8(0xff, 0x6b, 0x6b)
}

pub fn ok() -> Color {
    Color::from_rgb8(0x6e, 0xe7, 0xa8)
}

pub fn warn() -> Color {
    Color::from_rgb8(0xf0, 0xb3, 0x5b)
}

/// The optional per-profile identity colour lives in the core profile config so
/// it travels with the profile file; the GUI only maps it to dark shades.
pub use hyprmcsr_core::config::ProfileColor;

/// `(normal, hovered, pressed)` dark shades with enough contrast for white text.
fn profile_shades(color: ProfileColor) -> (Color, Color, Color) {
    match color {
        ProfileColor::Red => (
            Color::from_rgb8(0x7f, 0x2d, 0x2d),
            Color::from_rgb8(0x93, 0x36, 0x36),
            Color::from_rgb8(0x64, 0x22, 0x22),
        ),
        ProfileColor::Amber => (
            Color::from_rgb8(0x7a, 0x52, 0x16),
            Color::from_rgb8(0x8f, 0x62, 0x1e),
            Color::from_rgb8(0x5f, 0x3f, 0x10),
        ),
        ProfileColor::Green => (
            Color::from_rgb8(0x2f, 0x6b, 0x43),
            Color::from_rgb8(0x3a, 0x80, 0x52),
            Color::from_rgb8(0x24, 0x52, 0x34),
        ),
        ProfileColor::Blue => (
            Color::from_rgb8(0x2f, 0x4f, 0x8f),
            Color::from_rgb8(0x3a, 0x60, 0xaa),
            Color::from_rgb8(0x24, 0x3c, 0x6e),
        ),
        ProfileColor::Purple => (
            Color::from_rgb8(0x55, 0x3a, 0x85),
            Color::from_rgb8(0x66, 0x46, 0x9e),
            Color::from_rgb8(0x41, 0x2b, 0x64),
        ),
        ProfileColor::Teal => (
            Color::from_rgb8(0x2f, 0x6b, 0x6b),
            Color::from_rgb8(0x3a, 0x80, 0x80),
            Color::from_rgb8(0x24, 0x52, 0x52),
        ),
    }
}

/// The chip colour for the picker (the resting shade).
pub fn profile_swatch(color: ProfileColor) -> Color {
    profile_shades(color).0
}

/// Profile stripe colour: the mockup's `--profile` shade.
pub fn profile_stripe_color(color: ProfileColor) -> Color {
    profile_shades(color).1
}

/// Brighter profile identity colour for the active chip's small dot.
pub fn profile_dot_color(color: ProfileColor) -> Color {
    match color {
        ProfileColor::Red => Color::from_rgb8(0xd4, 0x6b, 0x6b),
        ProfileColor::Amber => Color::from_rgb8(0xd9, 0xa0, 0x4a),
        ProfileColor::Green => Color::from_rgb8(0x6b, 0xc9, 0x8a),
        ProfileColor::Blue => Color::from_rgb8(0x6b, 0x9b, 0xe0),
        ProfileColor::Purple => Color::from_rgb8(0x8a, 0x6b, 0xd4),
        ProfileColor::Teal => Color::from_rgb8(0x5f, 0xc4, 0xc4),
    }
}

pub fn window(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg())),
        text_color: Some(text_color()),
        ..container::Style::default()
    }
}

pub fn card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(panel())),
        border: Border {
            color: border(),
            width: 1.0,
            radius: 12.0.into(),
        },
        text_color: Some(text_color()),
        ..container::Style::default()
    }
}

pub fn inset(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(panel_alt())),
        border: Border {
            color: border(),
            width: 1.0,
            radius: 9.0.into(),
        },
        text_color: Some(text_color()),
        ..container::Style::default()
    }
}

/// Clickable profile row. The active profile keeps a full-row accent outline;
/// inactive rows stay neutral until hovered so the selection reads at a glance.
pub fn profile_row(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (background, border_color) = if active {
            (panel_alt(), accent())
        } else if hovered {
            (panel_alt(), border_strong())
        } else {
            (Color::TRANSPARENT, Color::TRANSPARENT)
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: text_color(),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 8.0.into(),
            },
            ..button::Style::default()
        }
    }
}

/// Header profile chip matching the #166 mockup. Active chips get `panel-alt`
/// and the purple `#4a3d63` outline; locked chips are dimmed and non-interactive.
pub fn profile_chip(
    active: bool,
    locked: bool,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        if locked || matches!(status, button::Status::Disabled) {
            let alpha = if active { 0.55 } else { 0.42 };
            let background = if active {
                Color {
                    a: alpha,
                    ..panel_alt()
                }
            } else {
                Color::TRANSPARENT
            };
            let border_color = if active {
                Color {
                    a: alpha,
                    ..Color::from_rgb8(0x4a, 0x3d, 0x63)
                }
            } else {
                Color::TRANSPARENT
            };
            return button::Style {
                background: Some(Background::Color(background)),
                text_color: Color {
                    a: alpha,
                    ..text_color()
                },
                border: Border {
                    color: border_color,
                    width: 1.0,
                    radius: 7.0.into(),
                },
                ..button::Style::default()
            };
        }
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (background, border_color, text_color) = if active {
            (
                panel_alt(),
                Color::from_rgb8(0x4a, 0x3d, 0x63),
                text_color(),
            )
        } else if hovered {
            (panel_alt(), border(), Color::WHITE)
        } else {
            (Color::TRANSPARENT, Color::TRANSPARENT, text_color())
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 7.0.into(),
            },
            ..button::Style::default()
        }
    }
}

pub fn banner_error(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgb8(0x3a, 0x1d, 0x1d))),
        border: Border {
            color: Color::from_rgb8(0x6b, 0x2b, 0x2b),
            width: 1.0,
            radius: 9.0.into(),
        },
        text_color: Some(text_color()),
        ..container::Style::default()
    }
}

/// Unified compact notice card: dark panel with a subtle outline.
pub fn notice_card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(panel())),
        border: Border {
            color: border(),
            width: 1.0,
            radius: 10.0.into(),
        },
        text_color: Some(text_color()),
        ..container::Style::default()
    }
}

/// Outer frame of a notice card: paints the level-colour accent stripe
/// without a fill-height child that would stretch the card in a full-height
/// overlay.
pub fn notice_card_frame(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            color: border(),
            width: 1.0,
            radius: 10.0.into(),
        },
        text_color: Some(text_color()),
        ..container::Style::default()
    }
}

/// Inner panel of a framed notice card.
pub fn notice_card_inset(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(panel())),
        border: Border {
            color: border(),
            width: 0.0,
            radius: iced::border::Radius {
                top_left: 6.0,
                top_right: 9.0,
                bottom_right: 9.0,
                bottom_left: 6.0,
            },
        },
        text_color: Some(text_color()),
        ..container::Style::default()
    }
}

pub fn tooltip(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(panel_alt())),
        border: Border {
            color: border_strong(),
            width: 1.0,
            radius: 6.0.into(),
        },
        text_color: Some(text_color()),
        ..container::Style::default()
    }
}

pub fn banner_lock(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgb8(0x2a, 0x24, 0x17))),
        border: Border {
            color: Color::from_rgb8(0x6b, 0x53, 0x2b),
            width: 1.0,
            radius: 9.0.into(),
        },
        text_color: Some(text_color()),
        ..container::Style::default()
    }
}

pub fn hero(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(panel())),
        border: Border {
            color: border(),
            width: 1.0,
            radius: 12.0.into(),
        },
        text_color: Some(text_color()),
        ..container::Style::default()
    }
}

pub fn muted_text(_theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(muted()),
    }
}

pub fn accent_text(_theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(accent()),
    }
}

pub fn danger_text(_theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(danger()),
    }
}

pub fn ok_text(_theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style { color: Some(ok()) }
}

pub fn warn_text(_theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(warn()),
    }
}

pub fn primary_button(_theme: &Theme, status: button::Status) -> button::Style {
    if matches!(status, button::Status::Disabled) {
        return button::Style {
            background: Some(Background::Color(panel_alt())),
            text_color: muted(),
            border: Border {
                color: border(),
                width: 1.0,
                radius: 9.0.into(),
            },
            ..button::Style::default()
        };
    }
    let background = match status {
        button::Status::Hovered => Color::from_rgb8(0x4f, 0x8c, 0xff),
        button::Status::Pressed => Color::from_rgb8(0x2f, 0x66, 0xd6),
        _ => accent_strong(),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: Color::WHITE,
        border: Border {
            color: accent(),
            width: 1.0,
            radius: 8.0.into(),
        },
        ..button::Style::default()
    }
}

/// The Start session button in the profile's chosen colour. White text on a
/// dark shade; the disabled state stays neutral like `primary_button`.
pub fn session_start(color: ProfileColor) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        if matches!(status, button::Status::Disabled) {
            return button::Style {
                background: Some(Background::Color(panel_alt())),
                text_color: muted(),
                border: Border {
                    color: border(),
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..button::Style::default()
            };
        }
        let (normal, hovered, pressed) = profile_shades(color);
        let background = match status {
            button::Status::Hovered => hovered,
            button::Status::Pressed => pressed,
            _ => normal,
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: Color::WHITE,
            border: Border {
                color: normal,
                width: 1.0,
                radius: 8.0.into(),
            },
            ..button::Style::default()
        }
    }
}

/// A small solid dot that identifies a profile by colour next to its name.
pub fn dot(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            color: border(),
            width: 1.0,
            radius: 5.0.into(),
        },
        ..container::Style::default()
    }
}

/// A small colour chip for the profile colour picker. `selected` draws a light
/// outline so the current choice is visible without relying on the colour alone.
pub fn swatch(color: Color, selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered);
        button::Style {
            background: Some(Background::Color(color)),
            text_color: Color::WHITE,
            border: Border {
                color: if selected || hovered {
                    text_color()
                } else {
                    border_strong()
                },
                width: if selected { 2.0 } else { 1.0 },
                radius: 6.0.into(),
            },
            ..button::Style::default()
        }
    }
}

/// Header icon button (44×40 in the mockup) and compact action button share
/// this neutral panel treatment with hover borders.
pub fn icon_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, border_color, text_color) = match status {
        button::Status::Hovered => (
            Color::from_rgb8(0x23, 0x2a, 0x35),
            Color::from_rgb8(0x4d, 0x5a, 0x6d),
            text_color(),
        ),
        button::Status::Pressed => (
            Color::from_rgb8(0x1a, 0x1f, 0x27),
            border_strong(),
            text_color(),
        ),
        button::Status::Disabled => (panel_alt(), border(), muted()),
        _ => (panel_alt(), border(), text_color()),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..button::Style::default()
    }
}

/// Compact `.cbtn` button (collapse, counter, expand).
pub fn compact_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, border_color, text_color) = match status {
        button::Status::Hovered => (
            Color::from_rgb8(0x22, 0x2a, 0x36),
            border_strong(),
            text_color(),
        ),
        button::Status::Pressed => (
            Color::from_rgb8(0x1a, 0x1f, 0x27),
            border_strong(),
            text_color(),
        ),
        button::Status::Disabled => (panel_alt(), border(), muted()),
        _ => (panel_alt(), border(), text_color()),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..button::Style::default()
    }
}

/// Compact Stop button: risk-coloured label with a subtle danger border.
pub fn compact_stop(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, border_color, text_color) = match status {
        button::Status::Hovered | button::Status::Pressed => (
            Color::from_rgba8(255, 107, 107, 0.07),
            Color::from_rgb8(0x7a, 0x3a, 0x3f),
            danger(),
        ),
        button::Status::Disabled => (panel_alt(), border(), muted()),
        _ => (panel_alt(), Color::from_rgb8(0x3b, 0x31, 0x36), danger()),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..button::Style::default()
    }
}

/// Large Stop-session button in the stopped/expanded hero.
pub fn stop_button_large(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, border_color) = match status {
        button::Status::Hovered | button::Status::Pressed => (
            Color::from_rgba8(255, 107, 107, 0.07),
            Color::from_rgb8(0x7a, 0x3a, 0x3f),
        ),
        button::Status::Disabled => (panel_alt(), border()),
        _ => (panel_alt(), Color::from_rgb8(0x3f, 0x30, 0x36)),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: if matches!(status, button::Status::Disabled) {
            muted()
        } else {
            danger()
        },
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..button::Style::default()
    }
}

/// `11×11` danger stop square used by both Stop buttons.
pub fn stop_square(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(danger())),
        border: Border {
            radius: 2.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// Large quick-launch tile from the full card (86×84 in the mockup).
pub fn tile(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, text_color, border_color) = match status {
        button::Status::Hovered => (
            Color::from_rgb8(0x23, 0x2a, 0x35),
            text_color(),
            border_strong(),
        ),
        button::Status::Pressed => (
            Color::from_rgb8(0x1a, 0x1f, 0x27),
            text_color(),
            border_strong(),
        ),
        button::Status::Disabled => (panel_alt(), muted(), border()),
        _ => (panel_alt(), text_color(), border()),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 9.0.into(),
        },
        ..button::Style::default()
    }
}

/// Compact quick-launch tile (42×42, radius 8, accent hover).
pub fn compact_tile(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, text_color, border_color) = match status {
        button::Status::Hovered => (Color::from_rgb8(0x22, 0x2a, 0x36), text_color(), accent()),
        button::Status::Pressed => (Color::from_rgb8(0x1a, 0x1f, 0x27), text_color(), accent()),
        button::Status::Disabled => (panel_alt(), muted(), border()),
        _ => (panel_alt(), text_color(), border()),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 8.0.into(),
        },
        ..button::Style::default()
    }
}

/// Vertical profile-colour stripe for the compact running window.
pub fn stripe(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            radius: 2.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// Small neutral pill for compact input-status indicators.
pub fn compact_indicator_chip(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(panel_alt())),
        border: Border {
            color: border(),
            width: 1.0,
            radius: 12.0.into(),
        },
        ..container::Style::default()
    }
}

/// Thin vertical separator used between compact-window groups.
pub fn divider(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(border())),
        ..container::Style::default()
    }
}

pub fn secondary_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, text_color) = match status {
        button::Status::Hovered => (Color::from_rgb8(0x26, 0x2d, 0x38), text_color()),
        button::Status::Pressed => (Color::from_rgb8(0x1a, 0x1f, 0x27), text_color()),
        button::Status::Disabled => (panel_alt(), muted()),
        _ => (panel_alt(), text_color()),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: Border {
            color: border(),
            width: 1.0,
            radius: 9.0.into(),
        },
        ..button::Style::default()
    }
}

/// Active navigation/tab state: clearly selected without competing with the
/// single primary call to action on a page.
/// Selectable pill used for widget choices in the scoped projector panel.
pub fn chip(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (background, border_color, text_color) = if active {
            (Color::from_rgb8(0x1e, 0x33, 0x53), accent(), text_color())
        } else if hovered {
            (panel_alt(), border_strong(), text_color())
        } else {
            (panel_alt(), border(), muted())
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 14.0.into(),
            },
            ..button::Style::default()
        }
    }
}

/// Text-only link-style button for inline expand/collapse controls.
pub fn link_button(_theme: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: None,
        text_color: if hovered { text_color() } else { accent() },
        border: Border::default(),
        ..button::Style::default()
    }
}

pub fn tab_active(_theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => Color::from_rgb8(0x26, 0x2d, 0x38),
        _ => panel_alt(),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: accent(),
        border: Border {
            color: border_strong(),
            width: 1.0,
            radius: 8.0.into(),
        },
        ..button::Style::default()
    }
}

/// A keyboard key that already has a binding: visible without competing with
/// the primary action or the currently edited key.
pub fn key_bound(_theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => Color::from_rgb8(0x2b, 0x4a, 0x7a),
        _ => Color::from_rgb8(0x1e, 0x33, 0x53),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: text_color(),
        border: Border {
            color: accent(),
            width: 1.0,
            radius: 7.0.into(),
        },
        ..button::Style::default()
    }
}

/// Full-window dim layer behind a modal. Clicking it dismisses the modal.
pub fn scrim(_theme: &Theme, _status: button::Status) -> button::Style {
    button::Style {
        background: Some(Background::Color(Color {
            a: 0.62,
            ..Color::BLACK
        })),
        text_color: Color::TRANSPARENT,
        ..button::Style::default()
    }
}

/// Non-dismissing dim layer behind a modal. It blocks pointer input to the
/// content underneath while leaving closing to explicit controls or Escape.
pub fn scrim_layer(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color {
            a: 0.62,
            ..Color::BLACK
        })),
        ..container::Style::default()
    }
}

pub fn danger_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, border) = match status {
        button::Status::Hovered => (Color::from_rgb8(0x2a, 0x1d, 0x20), danger()),
        button::Status::Pressed => (Color::from_rgb8(0x33, 0x20, 0x24), danger()),
        _ => (panel_alt(), border()),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: danger(),
        border: Border {
            color: border,
            width: 1.0,
            radius: 9.0.into(),
        },
        ..button::Style::default()
    }
}

/// Closed dropdown control: dark surface with a light-blue accent on hover and
/// while open, so it no longer looks like a light widget in the dark theme.
pub fn dropdown(_theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let (background, border_color) = match status {
        pick_list::Status::Hovered => (Color::from_rgb8(0x26, 0x2d, 0x38), accent()),
        pick_list::Status::Opened { .. } => (panel_alt(), accent()),
        pick_list::Status::Active => (panel_alt(), border_strong()),
    };
    pick_list::Style {
        text_color: text_color(),
        placeholder_color: muted(),
        handle_color: accent(),
        background: Background::Color(background),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 9.0.into(),
        },
    }
}

/// Dropdown menu uses the same dark panel treatment as the rest of the app.
pub fn dropdown_menu(_theme: &Theme) -> menu::Style {
    menu::Style {
        background: Background::Color(panel()),
        border: Border {
            color: border_strong(),
            width: 1.0,
            radius: 9.0.into(),
        },
        text_color: text_color(),
        selected_text_color: accent(),
        selected_background: Background::Color(panel_alt()),
        shadow: Shadow::default(),
    }
}

pub fn tab_button(_theme: &Theme, status: button::Status) -> button::Style {
    let active = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(Background::Color(if active {
            panel_alt()
        } else {
            Color::TRANSPARENT
        })),
        text_color: if active { text_color() } else { muted() },
        border: Border {
            color: if active { border() } else { Color::TRANSPARENT },
            width: 1.0,
            radius: 8.0.into(),
        },
        ..button::Style::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn danger_button_rests_with_a_neutral_outline_and_red_icon() {
        let style = danger_button(&Theme::Dark, button::Status::Active);
        assert_eq!(style.border.color, border());
        assert_eq!(style.text_color, danger());
    }

    #[test]
    fn danger_button_hover_emphasises_danger() {
        let style = danger_button(&Theme::Dark, button::Status::Hovered);
        assert_eq!(style.border.color, danger());
        assert_eq!(style.text_color, danger());
    }

    #[test]
    fn active_profile_row_keeps_the_accent_outline() {
        let style = profile_row(true)(&Theme::Dark, button::Status::Active);
        assert_eq!(style.border.color, accent());
        assert!(style.border.width > 0.0);
    }

    #[test]
    fn inactive_profile_row_rests_without_an_outline() {
        let style = profile_row(false)(&Theme::Dark, button::Status::Active);
        assert_eq!(style.border.color, Color::TRANSPARENT);
    }

    fn relative_luminance(color: Color) -> f64 {
        fn channel(value: f32) -> f64 {
            let value = value as f64;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
    }

    fn contrast_with_white(color: Color) -> f64 {
        1.05 / (relative_luminance(color) + 0.05)
    }

    #[test]
    fn every_profile_color_keeps_aa_contrast_for_its_white_label() {
        for color in ProfileColor::ALL {
            for status in [
                button::Status::Active,
                button::Status::Hovered,
                button::Status::Pressed,
            ] {
                let style = session_start(color)(&Theme::Dark, status);
                assert_eq!(style.text_color, Color::WHITE, "{color:?}");
                let Background::Color(bg) = style.background.unwrap() else {
                    panic!("solid background");
                };
                let ratio = contrast_with_white(bg);
                assert!(
                    ratio >= 4.5,
                    "{color:?} white label contrast {ratio:.2} is below WCAG AA 4.5"
                );
            }
            let disabled = session_start(color)(&Theme::Dark, button::Status::Disabled);
            assert_eq!(disabled.text_color, muted());
        }
    }

    #[test]
    fn profile_colors_are_distinct_and_round_trip() {
        let mut shades = std::collections::HashSet::new();
        for color in ProfileColor::ALL {
            let text = serde_json::to_string(&color).unwrap();
            let back: ProfileColor = serde_json::from_str(&text).unwrap();
            assert_eq!(back, color);
            let Background::Color(bg) = session_start(color)(&Theme::Dark, button::Status::Active)
                .background
                .unwrap()
            else {
                panic!("solid background");
            };
            assert!(
                shades.insert((bg.r.to_bits(), bg.g.to_bits(), bg.b.to_bits())),
                "{color:?} duplicates another shade"
            );
        }
    }
}
