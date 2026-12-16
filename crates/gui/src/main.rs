mod app;
mod client;
mod data;
mod icons;
mod main_screen;
mod monitor_editor;
mod notice;
mod projector_editor;
mod quick_launch;
mod region_picker;
mod settings;
mod style;
mod ui;

fn main() -> iced::Result {
    iced::daemon(app::App::new, app::App::update, app::App::view)
        .title(app::App::title)
        .theme(app::App::theme)
        .style(|_app, _theme| iced::theme::Style {
            background_color: iced::Color::TRANSPARENT,
            text_color: style::text_color(),
        })
        .subscription(app::App::subscription)
        .run()
}
