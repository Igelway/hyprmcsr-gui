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
    Edit,
    Duplicate,
    Delete,
    DeleteDanger,
    Plus,
    Keyboard,
    KeyboardOff,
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
handle!(edit, "../assets/icons/edit.png");
handle!(duplicate, "../assets/icons/duplicate.png");
handle!(delete, "../assets/icons/trash.png");
handle!(delete_danger, "../assets/icons/trash_danger.png");
handle!(plus, "../assets/icons/plus.png");
handle!(keyboard, "../assets/icons/keyboard.png");
handle!(keyboard_off, "../assets/icons/keyboard_off.png");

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
        Icon::Edit => edit(),
        Icon::Duplicate => duplicate(),
        Icon::Delete => delete(),
        Icon::DeleteDanger => delete_danger(),
        Icon::Plus => plus(),
        Icon::Keyboard => keyboard(),
        Icon::KeyboardOff => keyboard_off(),
    }
}

/// Picks the light or danger-coloured trash icon for a delete action.
pub fn delete_icon(danger: bool) -> Icon {
    if danger {
        Icon::DeleteDanger
    } else {
        Icon::Delete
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

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(icon: Icon) -> &'static [u8] {
        match icon {
            Icon::Gear => include_bytes!("../assets/icons/gear.png"),
            Icon::Update => include_bytes!("../assets/icons/update.png"),
            Icon::Play => include_bytes!("../assets/icons/play.png"),
            Icon::Minecraft => include_bytes!("../assets/icons/minecraft.png"),
            Icon::ChevronLeft => include_bytes!("../assets/icons/chevron_left.png"),
            Icon::ChevronRight => include_bytes!("../assets/icons/chevron_right.png"),
            Icon::ChevronUp => include_bytes!("../assets/icons/chevron_up.png"),
            Icon::ChevronDown => include_bytes!("../assets/icons/chevron_down.png"),
            Icon::Close => include_bytes!("../assets/icons/close.png"),
            Icon::Edit => include_bytes!("../assets/icons/edit.png"),
            Icon::Duplicate => include_bytes!("../assets/icons/duplicate.png"),
            Icon::Delete => include_bytes!("../assets/icons/trash.png"),
            Icon::DeleteDanger => include_bytes!("../assets/icons/trash_danger.png"),
            Icon::Plus => include_bytes!("../assets/icons/plus.png"),
            Icon::Keyboard => include_bytes!("../assets/icons/keyboard.png"),
            Icon::KeyboardOff => include_bytes!("../assets/icons/keyboard_off.png"),
        }
    }

    fn all_icons() -> [Icon; 16] {
        [
            Icon::Gear,
            Icon::Update,
            Icon::Play,
            Icon::Minecraft,
            Icon::ChevronLeft,
            Icon::ChevronRight,
            Icon::ChevronUp,
            Icon::ChevronDown,
            Icon::Close,
            Icon::Edit,
            Icon::Duplicate,
            Icon::Delete,
            Icon::DeleteDanger,
            Icon::Plus,
            Icon::Keyboard,
            Icon::KeyboardOff,
        ]
    }

    #[test]
    fn every_bundled_icon_is_a_64px_rgba_png() {
        for icon in all_icons() {
            let bytes = bytes(icon);
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{icon:?}");
            let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
            assert_eq!((width, height), (64, 64), "{icon:?}");
            assert_eq!(bytes[25], 6, "expected RGBA colour type for {icon:?}");
            let _ = handle(icon);
        }
    }
}
