//! The window's icons: Fluent UI System Icons (MIT, from the npm package @fluentui/svg-icons
//! 1.1.347), built into the program and found by their Fluent names.

use std::cell::RefCell;
use std::collections::HashMap;

use slint::Image;

macro_rules! icons {
    ($($name:literal => $file:literal,)*) => {
        const ICONS: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("../ui/icons/", $file, ".svg"))),)*];
    };
}

icons! {
    "add" => "add_20_regular",
    "arrow_clockwise" => "arrow_clockwise_20_regular",
    "arrow_download" => "arrow_download_20_regular",
    "arrow_right" => "arrow_right_20_regular",
    "arrow_sync" => "arrow_sync_20_regular",
    "arrow_undo" => "arrow_undo_20_regular",
    "arrow_up" => "arrow_up_20_regular",
    "arrow_upload" => "arrow_upload_20_regular",
    "broom" => "broom_20_regular",
    "checkmark" => "checkmark_20_regular",
    "chevron_down" => "chevron_down_20_regular",
    "chevron_right" => "chevron_right_20_regular",
    "chevron_up" => "chevron_up_20_regular",
    "cloud" => "cloud_20_regular",
    "cloud_checkmark" => "cloud_checkmark_20_regular",
    "cloud_error" => "cloud_error_20_regular",
    "cloud_off" => "cloud_off_20_regular",
    "copy" => "copy_20_regular",
    "delete" => "delete_20_regular",
    "dismiss" => "dismiss_20_regular",
    "document" => "document_20_regular",
    "document_copy" => "document_copy_20_regular",
    "edit" => "edit_20_regular",
    "error_circle" => "error_circle_20_regular",
    "folder" => "folder_20_regular",
    "folder_open" => "folder_open_20_regular",
    "globe" => "globe_20_regular",
    "history" => "history_20_regular",
    "info" => "info_20_regular",
    "lock_closed" => "lock_closed_20_regular",
    "more_horizontal" => "more_horizontal_20_regular",
    "navigation" => "navigation_20_regular",
    "pause" => "pause_20_regular",
    "person" => "person_20_regular",
    "person_add" => "person_add_20_regular",
    "person_delete" => "person_delete_20_regular",
    "pin_off" => "pin_off_20_regular",
    "play" => "play_20_regular",
    "power" => "power_20_regular",
    "rename" => "rename_20_regular",
    "save" => "save_20_regular",
    "search" => "search_20_regular",
    "settings" => "settings_20_regular",
    "sign_out" => "sign_out_20_regular",
    "text_bullet_list" => "text_bullet_list_20_regular",
    "warning" => "warning_20_filled",
    // The tray's: filled, as tray icons are.
    "tray_cloud_checkmark" => "cloud_checkmark_20_filled",
    "tray_cloud_error" => "cloud_error_20_filled",
    "tray_cloud_off" => "cloud_off_20_filled",
    "tray_cloud_sync" => "cloud_sync_20_filled",
    "tray_cloud" => "cloud_20_filled",
}

fn svg(name: &str) -> Option<&'static [u8]> {
    ICONS.iter().find(|(icon, _)| *icon == name).map(|(_, data)| *data)
}

/// The icons the window has asked for, each loaded once.
#[derive(Default)]
pub struct IconCache(RefCell<HashMap<String, Image>>);

impl IconCache {
    /// The icon `name`; nothing for a name the program does not have.
    pub fn get(&self, name: &str) -> Image {
        self.0
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| svg(name).and_then(|data| Image::load_from_svg_data(data).ok()).unwrap_or_default())
            .clone()
    }
}

/// A tray icon wants pixels: the filled `name` drawn 64 pixels wide in `rgb`, as ARGB32 in
/// network byte order.
pub fn tray(name: &str, rgb: [u8; 3]) -> ksni::Icon {
    let empty = ksni::Icon { width: 0, height: 0, data: Vec::new() };
    let Some(data) = svg(&format!("tray_{name}")) else { return empty };
    let data = String::from_utf8_lossy(data).replacen(r#"width="20" height="20""#, r#"width="64" height="64""#, 1);
    let Some(pixels) = Image::load_from_svg_data(data.as_bytes()).ok().and_then(|image| image.to_rgba8()) else {
        return empty;
    };
    let data = pixels.as_slice().iter().flat_map(|pixel| [pixel.a, rgb[0], rgb[1], rgb[2]]).collect();
    ksni::Icon { width: pixels.width() as i32, height: pixels.height() as i32, data }
}
