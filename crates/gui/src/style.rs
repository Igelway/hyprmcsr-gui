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

/// The profile that is currently running: a full-row highlight instead of a
/// small inline "Current" label, so the selected row reads at a glance.
pub fn profile_row_active(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(panel_alt())),
        border: Border {
            color: accent(),
            width: 1.0,
            radius: 8.0.into(),
        },
        text_color: Some(text_color()),
        ..container::Style::default()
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

pub fn banner_notice(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgb8(0x1d, 0x33, 0x28))),
        border: Border {
            color: Color::from_rgb8(0x2b, 0x6b, 0x4b),
            width: 1.0,
            radius: 9.0.into(),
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
            color: border_strong(),
            width: 1.0,
            radius: 14.0.into(),
        },
        text_color: Some(text_color()),
        shadow: Shadow {
            color: Color {
                a: 0.35,
                ..Color::BLACK
            },
            offset: iced::Vector::new(0.0, 12.0),
            blur_radius: 32.0,
        },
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
            radius: 9.0.into(),
        },
        ..button::Style::default()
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

pub fn danger_button(_theme: &Theme, status: button::Status) -> button::Style {
    let border = if matches!(status, button::Status::Hovered) {
        danger()
    } else {
        Color::from_rgb8(0x6b, 0x2b, 0x2b)
    };
    button::Style {
        background: Some(Background::Color(panel_alt())),
        text_color: Color::from_rgb8(0xff, 0xb3, 0xb3),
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
