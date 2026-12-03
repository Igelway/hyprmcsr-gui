mod app;
mod client;
mod data;
mod main_screen;
mod monitor_editor;
mod notice;
mod settings;
mod style;
mod ui;

fn main() -> iced::Result {
    iced::daemon(app::App::title, app::App::update, app::App::view)
        .theme(app::App::theme)
        .subscription(app::App::subscription)
        .run_with(app::App::new)
}
