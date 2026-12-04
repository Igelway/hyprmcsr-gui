use iced::widget::text::Text;
use iced::widget::{button, container, text, tooltip};
use iced::{Background, Border, Element, Fill, Length, Theme};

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

/// A small link to the matching topic page. The label names the topic; the
/// caller decides how the URL is opened.
pub fn doc_link<'a, M: Clone + 'a>(label: &'a str, on_press: M) -> Element<'a, M> {
    button(text(label).size(11))
        .on_press(on_press)
        .style(style::secondary_button)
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
