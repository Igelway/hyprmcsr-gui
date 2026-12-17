use iced::widget::{button, column, container, row, text, text_editor};
use iced::{Alignment, Element, Fill};

use crate::icons::Icon;
use crate::style;
use crate::ui::{icon_button, t_muted};

/// Opens the larger editing surface from the compact editor.
pub fn expand_button<'a, M: Clone + 'a>(on_press: M) -> Element<'a, M> {
    button(text("Expand editor"))
        .on_press(on_press)
        .style(style::secondary_button)
        .into()
}

/// Near-full-height editor shared by the Advanced and Monitors raw JSON views.
/// The caller keeps ownership of the editor content and the tab's action row.
pub fn expanded<'a, M: Clone + 'a>(
    title: &'a str,
    hint: &'a str,
    content: &'a text_editor::Content,
    on_action: impl Fn(text_editor::Action) -> M + 'a,
    banner: Option<Element<'a, M>>,
    actions: Element<'a, M>,
    on_close: M,
) -> Element<'a, M> {
    let header = row![
        column![text(title).size(18), t_muted(hint).size(12)]
            .spacing(3)
            .width(Fill),
        icon_button(
            Icon::Close,
            "Close editor",
            on_close,
            style::secondary_button
        ),
    ]
    .spacing(12)
    .width(Fill)
    .align_y(Alignment::Center);

    let mut body = column![header].spacing(12).height(Fill).width(Fill);

    if let Some(banner) = banner {
        body = body.push(banner);
    }

    body = body.push(
        text_editor(content)
            .on_action(on_action)
            .height(Fill)
            .padding(10),
    );
    body = body.push(actions);

    container(body)
        .padding(16)
        .width(Fill)
        .height(Fill)
        .style(style::card)
        .into()
}
