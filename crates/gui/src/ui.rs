use iced::widget::text::Text;
use iced::widget::{button, container, text, tooltip};
use iced::{Background, Border, Element, Fill, Length, Theme};

use crate::icons::{self, Icon};
use crate::style;

/// A compact glyph button with a supplemental tooltip. The glyph stays visible
/// as the button label; the tooltip names the action for keyboard and pointer
/// users without replacing the text.
pub fn icon_button<'a, M: Clone + 'a>(
    glyph: &'static str,
    tooltip_text: &'static str,
    on_press: M,
    style_fn: fn(&Theme, button::Status) -> button::Style,
) -> Element<'a, M> {
    tooltip(
        button(text(glyph).size(15))
            .on_press(on_press)
            .style(style_fn),
        text(tooltip_text).size(11),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .style(style::tooltip)
    .into()
}

/// Pencil glyph used for edit actions. Text presentation keeps the button's
/// foreground colour instead of forcing a coloured emoji.
pub const EDIT_GLYPH: &str = "\u{270e}";
/// Duplicate glyph (two joined squares). A text-presentation math symbol keeps
/// the button's foreground colour instead of forcing a coloured emoji.
pub const DUPLICATE_GLYPH: &str = "\u{29c9}";
/// Trash glyph used for delete/remove actions. The text variation selector asks
/// for the monochrome form so the danger button's red colour applies.
pub const DELETE_GLYPH: &str = "\u{1f5d1}\u{fe0e}";

/// Compact, consistent edit action. The tooltip keeps the action named.
pub fn edit_button<'a, M: Clone + 'a>(hint: &'static str, on_press: M) -> Element<'a, M> {
    icon_button(EDIT_GLYPH, hint, on_press, style::secondary_button)
}

/// Compact, consistent duplicate action. The tooltip keeps the action named.
pub fn duplicate_button<'a, M: Clone + 'a>(hint: &'static str, on_press: M) -> Element<'a, M> {
    icon_button(DUPLICATE_GLYPH, hint, on_press, style::secondary_button)
}

/// Compact, consistent delete/remove action. Keeps the trash glyph red on a
/// neutral-outline danger button; the tooltip keeps the action named.
pub fn delete_button<'a, M: Clone + 'a>(hint: &'static str, on_press: M) -> Element<'a, M> {
    icon_button(DELETE_GLYPH, hint, on_press, style::danger_button)
}

/// Sized variant used by the compact window's 36×42 icon-only buttons.
pub fn icon_action_sized<'a, M: Clone + 'a>(
    icon: Icon,
    hint: impl Into<String>,
    on_press: Option<M>,
    style_fn: fn(&Theme, button::Status) -> button::Style,
    width: f32,
    height: f32,
    icon_size: f32,
) -> Element<'a, M> {
    let enabled = on_press.is_some();
    let content = container(icons::image::<M>(
        icon,
        icon_size,
        if enabled { 1.0 } else { 0.38 },
    ))
    .width(Fill)
    .height(Fill)
    .center_x(Fill)
    .center_y(Fill);
    let button = button(content)
        .padding(0)
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .style(style_fn);
    let button = match on_press {
        Some(message) => button.on_press(message),
        None => button,
    };
    tooltip(
        button,
        text(hint.into()).size(11),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .style(style::tooltip)
    .into()
}

/// Wraps a control in a short supplemental hover tooltip. Use it for action
/// buttons whose label does not fully explain what happens; critical rules
/// stay visible inline.
pub fn tip<'a, M: Clone + 'a>(
    content: impl Into<Element<'a, M>>,
    hint: impl Into<String>,
) -> Element<'a, M> {
    tooltip(
        content,
        text(hint.into()).size(11),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .style(style::tooltip)
    .into()
}

/// Thin vertical separator for compact rows.
pub fn v_divider<'a, M: 'a>(height: f32) -> Element<'a, M> {
    container(text(""))
        .width(Length::Fixed(1.0))
        .height(Length::Fixed(height))
        .style(style::divider)
        .into()
}

pub fn t_muted<'a>(value: impl Into<String>) -> Text<'a> {
    text(value.into()).style(style::muted_text)
}

pub fn t_accent<'a>(value: impl Into<String>) -> Text<'a> {
    text(value.into()).style(style::accent_text)
}

pub fn t_warn<'a>(value: impl Into<String>) -> Text<'a> {
    text(value.into()).style(style::warn_text)
}

pub fn t_ok<'a>(value: impl Into<String>) -> Text<'a> {
    text(value.into()).style(style::ok_text)
}

pub fn t_danger<'a>(value: impl Into<String>) -> Text<'a> {
    text(value.into()).style(style::danger_text)
}

pub fn card<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(content)
        .padding(16)
        .width(Fill)
        .style(style::card)
        .into()
}

pub fn status_dot<'a, M: 'a>(color: iced::Color) -> Element<'a, M> {
    container(text(""))
        .width(Length::Fixed(10.0))
        .height(Length::Fixed(10.0))
        .style(move |_| iced::widget::container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: 5.0.into(),
                ..Border::default()
            },
            ..iced::widget::container::Style::default()
        })
        .into()
}

pub fn badge<'a>(label: &str, accent: bool) -> Text<'a> {
    let value = format!(" {label} ");
    if accent {
        t_accent(value)
    } else {
        t_muted(value)
    }
}

pub fn monitor_field<'a, M: 'a>(label: &str, control: impl Into<Element<'a, M>>) -> Element<'a, M> {
    iced::widget::column![t_muted(label.to_string()).size(11), control.into()]
        .spacing(4)
        .width(Fill)
        .into()
}
