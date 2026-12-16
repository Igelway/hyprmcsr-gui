use std::sync::LazyLock;

use iced::widget::image::Handle;
use iced::{Element, Length};

/// Small bundled vector-like raster icons used by the main window. They are
/// embedded in the binary so the app does not depend on system fonts or an SVG
/// renderer feature and still works in AppImage/.deb builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Gear,
    Update,
    Play,
    Minecraft,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronDown,
    Close,
}

macro_rules! handle {
    ($name:ident, $path:literal) => {
        fn $name() -> Handle {
            static HANDLE: LazyLock<Handle> =
                LazyLock::new(|| Handle::from_bytes(&include_bytes!($path)[..]));
            HANDLE.clone()
        }
    };
}

handle!(gear, "../assets/icons/gear.png");
handle!(update, "../assets/icons/update.png");
handle!(play, "../assets/icons/play.png");
handle!(minecraft, "../assets/icons/minecraft.png");
handle!(chevron_left, "../assets/icons/chevron_left.png");
handle!(chevron_right, "../assets/icons/chevron_right.png");
handle!(chevron_up, "../assets/icons/chevron_up.png");
handle!(chevron_down, "../assets/icons/chevron_down.png");
handle!(close, "../assets/icons/close.png");

fn handle(icon: Icon) -> Handle {
    match icon {
        Icon::Gear => gear(),
        Icon::Update => update(),
        Icon::Play => play(),
        Icon::Minecraft => minecraft(),
        Icon::ChevronLeft => chevron_left(),
        Icon::ChevronRight => chevron_right(),
        Icon::ChevronUp => chevron_up(),
        Icon::ChevronDown => chevron_down(),
        Icon::Close => close(),
    }
}

/// Draws an icon at a fixed logical size. `opacity` dims disabled controls
/// without needing a second raster variant per state.
pub fn image<'a, M: 'a>(icon: Icon, size: f32, opacity: f32) -> Element<'a, M> {
    iced::widget::image(handle(icon))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .opacity(opacity)
        .into()
}
