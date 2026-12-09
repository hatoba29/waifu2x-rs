//! Main menu: translated labels and enabled/checked state (C++ `loadMenuString`
//! and the `SnowSetting::check*` functions).
//!
//! The menu comes from the resource script; its item order is relied upon here.

use snowshell_core::converter::ConverterKind;
use snowshell_core::locale::{Language, Strings};
use snowshell_core::settings::{MenuState, Noise, Scale};
use windows::Win32::UI::WindowsAndMessaging::{
    CheckMenuItem, EnableMenuItem, GetSubMenu, HMENU, MENU_ITEM_FLAGS, MENUITEMINFOW, MF_BYCOMMAND, MF_BYPOSITION,
    MF_CHECKED, MF_ENABLED, MF_GRAYED, MF_UNCHECKED, MIIM_STRING, SetMenuItemInfoW,
};
use windows::core::PWSTR;

use super::ids::*;

/// Top-level positions in `IDR_MENU1`.
const FILE: u32 = 0;
const NOISE: u32 = 1;
const SCALE: u32 = 2;
const GPU: u32 = 3;
const TTA: u32 = 4;
const EXPORT: u32 = 5;
const CONFIRM: u32 = 6;
const LANGUAGE: u32 = 7;
const CONVERTER: u32 = 8;
/// Position of "show conversion output" in the Confirm menu (after a separator).
const DEBUG_POSITION: u32 = 3;

/// Sets the translated labels. Items without a translation (ratios, GPU, TTA,
/// languages, converters) keep their resource text, as in the C++ version.
pub fn localize(menu: HMENU, strings: &Strings) {
    for (position, text) in [
        (FILE, &strings.menu_file),
        (NOISE, &strings.menu_noise),
        (SCALE, &strings.menu_scale),
        (EXPORT, &strings.menu_export),
        (CONFIRM, &strings.menu_confirm),
    ] {
        set_text(menu, position, true, text);
    }
    for (id, text) in [
        (ID_MENU_FILE_IMGSEL, &strings.menu_file_image_select),
        (ID_MENU_FILE_CREDIT, &strings.menu_file_credit),
        (ID_MENU_FILE_QUIT, &strings.menu_file_quit),
        (ID_MENU_NOISE_NONE, &strings.menu_noise_none),
        (ID_MENU_NOISE_LOW, &strings.menu_noise_low),
        (ID_MENU_NOISE_MID, &strings.menu_noise_mid),
        (ID_MENU_NOISE_HIGH, &strings.menu_noise_high),
        (ID_MENU_NOISE_VERY_HIGH, &strings.menu_noise_very_high),
        (ID_MENU_SCALE_CUSTOM, &strings.menu_scale_custom),
        (ID_MENU_GPU_CPU, &strings.menu_gpu_cpu),
        (ID_MENU_GPU_GPU, &strings.menu_gpu_gpu),
        (ID_MENU_TTA_DISABLED, &strings.menu_tta_disabled),
        (ID_MENU_TTA_ENABLED, &strings.menu_tta_enabled),
        (ID_MENU_EXPORT_SAME, &strings.menu_export_same),
        (ID_MENU_EXPORT_NEW, &strings.menu_export_new),
        (ID_MENU_CONFIRM_SHOW, &strings.menu_confirm_show),
        (ID_MENU_CONFIRM_HIDE, &strings.menu_confirm_skip),
        (ID_MENU_CONFIRM_DEBUG, &strings.menu_confirm_debug),
    ] {
        set_text(menu, u32::from(id), false, text);
    }
}

/// Changes only the label, keeping submenus and state.
fn set_text(menu: HMENU, item: u32, by_position: bool, text: &str) {
    let mut wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_STRING,
        dwTypeData: PWSTR(wide.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: `wide` outlives the call; the menu copies the text.
    let _ = unsafe { SetMenuItemInfoW(menu, item, by_position, &info) };
}

/// Applies `state`. `available` tells which converters can be selected; the C++
/// version left missing converters enabled and ignored the click.
pub fn apply(menu: HMENU, state: &MenuState, available: impl Fn(ConverterKind) -> bool) {
    // SAFETY: plain menu calls on a menu owned by the main window.
    unsafe {
        let submenu = |position: u32| GetSubMenu(menu, position as i32);
        let enable = |menu: HMENU, item: u32, flags: MENU_ITEM_FLAGS, enabled: bool| {
            let _ = EnableMenuItem(menu, item, flags | if enabled { MF_ENABLED } else { MF_GRAYED });
        };
        let check = |menu: HMENU, item: u32, flags: MENU_ITEM_FLAGS, checked: bool| {
            CheckMenuItem(menu, item, (flags | if checked { MF_CHECKED } else { MF_UNCHECKED }).0);
        };

        enable(menu, NOISE, MF_BYPOSITION, state.noise_enabled);
        let noise = submenu(NOISE);
        for (position, &level) in Noise::ALL.iter().enumerate() {
            let position = position as u32;
            enable(noise, position, MF_BYPOSITION, state.noise_items_enabled[level.index()]);
            check(noise, position, MF_BYPOSITION, level == state.noise_checked);
        }

        // Scale items are in menu order x1.0..x4.0, Custom; their IDs follow the
        // config.ini order instead, so address them by command.
        let scale = submenu(SCALE);
        for &preset in Scale::ALL {
            let id = u32::from(ID_MENU_SCALE_x1_0) + preset.index() as u32;
            enable(scale, id, MF_BYCOMMAND, state.scale_items_enabled[preset.index()]);
            check(scale, id, MF_BYCOMMAND, preset == state.scale_checked);
        }

        enable(menu, GPU, MF_BYPOSITION, state.gpu_enabled);
        let gpu = submenu(GPU);
        check(gpu, 0, MF_BYPOSITION, state.gpu_checked.index() == 0);
        check(gpu, 1, MF_BYPOSITION, state.gpu_checked.index() == 1);

        enable(menu, TTA, MF_BYPOSITION, state.tta_enabled);
        let tta = submenu(TTA);
        check(tta, 0, MF_BYPOSITION, state.tta_checked.index() == 0);
        check(tta, 1, MF_BYPOSITION, state.tta_checked.index() == 1);

        let export = submenu(EXPORT);
        check(export, 0, MF_BYPOSITION, state.export_checked.index() == 0);
        check(export, 1, MF_BYPOSITION, state.export_checked.index() == 1);

        let confirm = submenu(CONFIRM);
        check(confirm, 0, MF_BYPOSITION, state.confirm_checked.index() == 0);
        check(confirm, 1, MF_BYPOSITION, state.confirm_checked.index() == 1);
        check(confirm, DEBUG_POSITION, MF_BYPOSITION, state.debug_checked);

        let language = submenu(LANGUAGE);
        for index in 0..Language::COUNT {
            check(
                language,
                index as u32,
                MF_BYPOSITION,
                index == state.language_checked.index(),
            );
        }

        let converter = submenu(CONVERTER);
        for kind in ConverterKind::ALL {
            let position = kind.index() as u32;
            enable(converter, position, MF_BYPOSITION, available(kind));
            check(
                converter,
                position,
                MF_BYPOSITION,
                Some(kind) == state.converter_checked,
            );
        }
    }
}
