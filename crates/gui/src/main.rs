mod app;
mod client;
mod data;
mod main_screen;
mod monitor_editor;
mod notice;
mod projector_editor;
mod region_picker;
mod settings;
mod style;
mod ui;

fn main() -> iced::Result {
    iced::daemon(app::App::new, app::App::update, app::App::view)
        .title(app::App::title)
        .theme(app::App::theme)
        .subscription(app::App::subscription)
        .run()
}
