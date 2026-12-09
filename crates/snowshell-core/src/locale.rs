//! UI languages and their strings.
//!
//! Language files are UTF-8 `KEY=value` files in `lang/`, embedded at build time
//! (the C++ version extracted UTF-16 files next to the executable). Keys missing from
//! a language fall back to English, the only file required to be complete.

/// Background bitmap variant drawn behind the main window text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    Default,
    Korean,
    Japanese,
    Chinese,
    Portuguese,
}

struct LanguageEntry {
    file: &'static str,
    source: &'static str,
    background: Background,
}

macro_rules! language {
    ($file:literal, $background:ident) => {
        LanguageEntry {
            file: $file,
            source: include_str!(concat!("../lang/", $file)),
            background: Background::$background,
        }
    };
}

/// Indexed by the config.ini `Lang` value and the Language menu position.
///
/// TODO: index 8 repeats Swedish and `lang/Spanish.ini` is unused; this mirrors the
/// C++ version until it is decided whether index 8 should become Spanish.
const LANGUAGES: [LanguageEntry; 10] = [
    language!("Korean.ini", Korean),
    language!("English.ini", Default),
    language!("Japanese.ini", Japanese),
    language!("Chinese.ini", Chinese),
    language!("German.ini", Default),
    language!("Swedish.ini", Default),
    language!("Portuguese.ini", Portuguese),
    language!("Ukrainian.ini", Default),
    language!("Swedish.ini", Default),
    language!("Russian.ini", Default),
];

const ENGLISH: Language = Language(1);

/// A UI language, identified by its config.ini `Lang` index (0..=9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Language(u8);

impl Language {
    pub const COUNT: usize = LANGUAGES.len();
    pub const ENGLISH: Self = ENGLISH;

    /// Reads the config.ini `Lang` value. Out-of-range values select Korean (index 0),
    /// as in the C++ version; a missing value is handled by the caller.
    pub fn from_config(value: i32) -> Self {
        match u8::try_from(value) {
            Ok(index) if usize::from(index) < Self::COUNT => Self(index),
            _ => Self(0),
        }
    }

    /// Menu position of the language menu item.
    pub fn from_index(index: usize) -> Option<Self> {
        u8::try_from(index)
            .ok()
            .filter(|&i| usize::from(i) < Self::COUNT)
            .map(Self)
    }

    /// First run: picks the language whose file name contains the OS language's
    /// English name (`GetLocaleInfo(LOCALE_SENGLANGUAGE)`, e.g. "Korean").
    pub fn from_os_language(english_name: &str) -> Option<Self> {
        if english_name.is_empty() {
            return None;
        }
        LANGUAGES
            .iter()
            .position(|entry| entry.file.contains(english_name))
            .map(|i| Self(i as u8))
    }

    pub fn index(self) -> usize {
        usize::from(self.0)
    }

    pub fn file_name(self) -> &'static str {
        LANGUAGES[self.index()].file
    }

    pub fn background(self) -> Background {
        LANGUAGES[self.index()].background
    }

    /// Strings of this language, with English for missing keys.
    pub fn strings(self) -> Strings {
        let mut strings = Strings::default();
        apply(&mut strings, LANGUAGES[ENGLISH.index()].source);
        if self != ENGLISH {
            apply(&mut strings, LANGUAGES[self.index()].source);
        }
        strings
    }
}

fn apply(strings: &mut Strings, source: &str) {
    for (key, value) in parse(source) {
        strings.set(key, value);
    }
}

/// Parses `KEY=value` lines. Blank lines, `;`/`#` comments and `[section]` headers are
/// skipped; keys and values are trimmed and `\n` in values becomes a line break.
fn parse(source: &str) -> impl Iterator<Item = (&str, String)> {
    source.lines().filter_map(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with([';', '#', '[']) {
            return None;
        }
        let (key, value) = line.split_once('=')?;
        Some((key.trim(), value.trim().replace("\\n", "\n")))
    })
}

macro_rules! strings {
    ($($field:ident = $key:literal,)*) => {
        /// All translatable UI strings.
        #[derive(Debug, Clone, Default, PartialEq, Eq)]
        pub struct Strings {
            /// Left offset of the value column, in units of 12.5 px (`INT_TEXT_TAB`).
            pub text_tab: i32,
            $(pub $field: String,)*
        }

        impl Strings {
            /// Every key a language file may contain.
            pub const KEYS: &[&str] = &["INT_TEXT_TAB", $($key,)*];

            /// Stores a value; unknown keys and non-numeric `INT_TEXT_TAB` are ignored.
            fn set(&mut self, key: &str, value: String) -> bool {
                match key {
                    "INT_TEXT_TAB" => match value.parse() {
                        Ok(tab) => self.text_tab = tab,
                        Err(_) => return false,
                    },
                    $($key => self.$field = value,)*
                    _ => return false,
                }
                true
            }
        }
    };
}

strings! {
    menu_file = "STRING_MENU_FILE",
    menu_noise = "STRING_MENU_NOISE",
    menu_scale = "STRING_MENU_SCALE",
    menu_export = "STRING_MENU_EXPORT",
    menu_confirm = "STRING_MENU_CONFIRM",
    menu_file_image_select = "STRING_MENU_FILE_IMAGE_SEL",
    menu_file_credit = "STRING_MENU_FILE_CREDIT",
    menu_file_quit = "STRING_MENU_FILE_QUIT",
    menu_noise_none = "STRING_MENU_NOISE_NONE",
    menu_noise_low = "STRING_MENU_NOISE_LOW",
    menu_noise_mid = "STRING_MENU_NOISE_MID",
    menu_noise_high = "STRING_MENU_NOISE_HIGH",
    menu_noise_very_high = "STRING_MENU_NOISE_VERY_HIGH",
    menu_scale_custom = "STRING_MENU_SCALE_CUSTOM",
    menu_gpu_cpu = "STRING_MENU_GPU_CPU",
    menu_gpu_gpu = "STRING_MENU_GPU_GPU",
    menu_tta_disabled = "STRING_MENU_TTA_DISABLED",
    menu_tta_enabled = "STRING_MENU_TTA_ENABLED",
    menu_export_same = "STRING_MENU_EXPORT_SAME",
    menu_export_new = "STRING_MENU_EXPORT_NEW",
    menu_confirm_show = "STRING_MENU_CONFIRM_SHOW",
    menu_confirm_skip = "STRING_MENU_CONFIRM_SKIP",
    menu_confirm_debug = "STRING_MENU_CONFIRM_DEBUG",
    text_noise = "STRING_TEXT_NOISE",
    text_noise_none = "STRING_TEXT_NOISE_NONE",
    text_noise_low = "STRING_TEXT_NOISE_LOW",
    text_noise_mid = "STRING_TEXT_NOISE_MID",
    text_noise_high = "STRING_TEXT_NOISE_HIGH",
    text_noise_very_high = "STRING_TEXT_NOISE_VERY_HIGH",
    text_scale = "STRING_TEXT_SCALE",
    text_gpu = "STRING_TEXT_GPU",
    text_export = "STRING_TEXT_EXPORT",
    text_export_same = "STRING_TEXT_EXPORT_SAME",
    text_export_new = "STRING_TEXT_EXPORT_NEW",
    text_confirm = "STRING_TEXT_CONFIRM",
    text_confirm_show = "STRING_TEXT_CONFIRM_SHOW",
    text_confirm_skip = "STRING_TEXT_CONFIRM_SKIP",
    confirm_title = "STRING_TEXT_CONFIRM_TITLE",
    confirm_message = "STRING_TEXT_CONFIRM_MESSAGE",
    confirm_custom_scale_title = "STRING_TEXT_CONFIRM_CUSTOM_SCALE_TITLE",
    confirm_custom_scale_message = "STRING_TEXT_CONFIRM_CUSTOM_SCALE_MESSAGE",
    no_converter_title = "STRING_TEXT_NOCONVERTER_TITLE",
    no_converter_message = "STRING_TEXT_NOCONVERTER_MESSAGE",
    too_long_path_title = "STRING_TEXT_TOO_LONG_PATH_TITLE",
    too_long_path_message = "STRING_TEXT_TOO_LONG_PATH_MESSAGE",
    too_long_path_count = "STRING_TEXT_TOO_LONG_PATH_MESSAGE_COUNT",
    abort_convert_title = "STRING_TEXT_ABORT_CONVERT_TITLE",
    abort_convert_message = "STRING_TEXT_ABORT_CONVERT_MESSAGE",
    convert_error_title = "STRING_TEXT_CONVERT_ERROR_TITLE",
    convert_error_message = "STRING_TEXT_CONVERT_ERROR_MESSAGE",
    convert_error_input = "STRING_TEXT_CONVERT_ERROR_INPUT",
    convert_error_model = "STRING_TEXT_CONVERT_ERROR_MODEL",
    convert_error_reason = "STRING_TEXT_CONVERT_ERROR_REASON",
    convert_error_log = "STRING_TEXT_CONVERT_ERROR_LOG",
    convert_error_log_failed = "STRING_TEXT_CONVERT_ERROR_LOG_FAILED",
    convert_process_failed = "STRING_TEXT_CONVERT_PROCESS_FAILED",
    convert_output_failed = "STRING_TEXT_CONVERT_OUTPUT_FAILED",
    convert_thread_failed = "STRING_TEXT_CONVERT_THREAD_FAILED",
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPANISH: &str = include_str!("../lang/Spanish.ini");

    fn keys(source: &str) -> Vec<&str> {
        parse(source).map(|(key, _)| key).collect()
    }

    #[test]
    fn english_defines_every_key_exactly_once() {
        let mut found = keys(LANGUAGES[ENGLISH.index()].source);
        found.sort_unstable();
        let mut expected = Strings::KEYS.to_vec();
        expected.sort_unstable();
        assert_eq!(found, expected);
    }

    #[test]
    fn every_language_uses_only_known_keys() {
        let sources = LANGUAGES
            .iter()
            .map(|entry| (entry.file, entry.source))
            .chain([("Spanish.ini", SPANISH)]);
        for (file, source) in sources {
            let mut strings = Strings::default();
            for (key, value) in parse(source) {
                assert!(strings.set(key, value), "{file}: unknown or invalid key {key}");
            }
        }
    }

    #[test]
    fn missing_keys_fall_back_to_english() {
        let german = Language::from_config(4).strings();
        assert_eq!(german.menu_file, "Datei");
        assert_eq!(german.convert_error_title, "Conversion error");
        assert_eq!(german.text_tab, 18);
    }

    #[test]
    fn unescapes_line_breaks() {
        let english = Language::ENGLISH.strings();
        assert_eq!(
            english.confirm_message,
            "Large image will require high spec.\nDo you want to continue?"
        );
    }

    #[test]
    fn parses_lines() {
        let parsed: Vec<_> = parse("; comment\n[Menu]\n KEY = a\\nb \nno_equals\n\nEMPTY=\n").collect();
        assert_eq!(parsed, [("KEY", "a\nb".to_owned()), ("EMPTY", String::new())]);
    }

    #[test]
    fn maps_config_values() {
        assert_eq!(Language::from_config(1), Language::ENGLISH);
        assert_eq!(Language::from_config(9).file_name(), "Russian.ini");
        // Out of range selects Korean, as before.
        assert_eq!(Language::from_config(10).index(), 0);
        assert_eq!(Language::from_config(-5).index(), 0);
        assert_eq!(Language::from_index(10), None);
    }

    #[test]
    fn detects_os_language() {
        assert_eq!(Language::from_os_language("Korean").map(Language::index), Some(0));
        assert_eq!(Language::from_os_language("Japanese").map(Language::index), Some(2));
        assert_eq!(Language::from_os_language("Swedish").map(Language::index), Some(5));
        assert_eq!(Language::from_os_language("French"), None);
        assert_eq!(Language::from_os_language(""), None);
    }

    #[test]
    fn picks_backgrounds() {
        assert_eq!(Language::from_config(0).background(), Background::Korean);
        assert_eq!(Language::from_config(6).background(), Background::Portuguese);
        assert_eq!(Language::from_config(7).background(), Background::Default);
    }
}
