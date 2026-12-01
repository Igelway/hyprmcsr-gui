use iced::widget::text::Text;
use iced::widget::{container, text};
use iced::{Background, Border, Element, Fill, Length};

use crate::style;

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
