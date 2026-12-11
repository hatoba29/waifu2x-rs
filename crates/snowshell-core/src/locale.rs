//! UI languages and their strings.
//!
//! Language files are UTF-8 `KEY=value` files in `lang/`, embedded at build time
//! (the C++ version extracted UTF-16 files next to the executable). Keys missing from
//! a language fall back to English, the only file required to be complete.

struct LanguageEntry {
    file: &'static str,
    source: &'static str,
}

macro_rules! language {
    ($file:literal) => {
        LanguageEntry {
            file: $file,
            source: include_str!(concat!("../lang/", $file)),
        }
    };
}

/// Indexed by the config.ini `Lang` value and the language list position.
///
/// Versions before 3.1 also had German (4), Swedish (5, 8), Portuguese (6),
/// Ukrainian (7) and Russian (9); those values now select English.
const LANGUAGES: [LanguageEntry; 4] = [
    language!("Korean.ini"),
    language!("English.ini"),
    language!("Japanese.ini"),
    language!("Chinese.ini"),
];

const ENGLISH: Language = Language(1);

/// A UI language, identified by its config.ini `Lang` index (0..=3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Language(u8);

impl Language {
    pub const COUNT: usize = LANGUAGES.len();
    pub const ENGLISH: Self = ENGLISH;

    /// Reads the config.ini `Lang` value. Out-of-range values, including removed
    /// languages, select English; a missing value is handled by the caller.
    pub fn from_config(value: i32) -> Self {
        u8::try_from(value)
            .ok()
            .filter(|&i| usize::from(i) < Self::COUNT)
            .map_or(ENGLISH, Self)
    }

    /// Position in the language list.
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

    /// The language's name in itself, for the language list.
    pub fn native_name(self) -> &'static str {
        ["한국어", "English", "日本語", "中文"][self.index()]
    }

    pub fn file_name(self) -> &'static str {
        LANGUAGES[self.index()].file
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
            $(pub $field: String,)*
        }

        impl Strings {
            /// Every key a language file may contain.
            pub const KEYS: &[&str] = &[$($key,)*];

            /// Stores a value; unknown keys are ignored.
            fn set(&mut self, key: &str, value: String) -> bool {
                match key {
                    $($key => self.$field = value,)*
                    _ => return false,
                }
                true
            }
        }
    };
}

strings! {
    about = "STRING_UI_ABOUT",
    ok = "STRING_UI_OK",
    yes = "STRING_UI_YES",
    no = "STRING_UI_NO",
    quit = "STRING_UI_QUIT",
    drop_title = "STRING_UI_DROP_TITLE",
    drop_folders = "STRING_UI_DROP_FOLDERS",
    drop_release = "STRING_UI_DROP_RELEASE",
    choose_file = "STRING_UI_CHOOSE_FILE",
    converting = "STRING_UI_CONVERTING",
    cancel_hint = "STRING_UI_CANCEL_HINT",
    settings = "STRING_UI_SETTINGS",
    tab_convert = "STRING_UI_TAB_CONVERT",
    tab_output = "STRING_UI_TAB_OUTPUT",
    tab_general = "STRING_UI_TAB_GENERAL",
    converter = "STRING_UI_CONVERTER",
    noise = "STRING_UI_NOISE",
    scale = "STRING_UI_SCALE",
    custom_scale = "STRING_UI_CUSTOM_SCALE",
    device = "STRING_UI_DEVICE",
    tta = "STRING_UI_TTA",
    format = "STRING_UI_FORMAT",
    jpeg_quality = "STRING_UI_JPEG_QUALITY",
    webp_quality = "STRING_UI_WEBP_QUALITY",
    png_compression = "STRING_UI_PNG_COMPRESSION",
    export = "STRING_UI_EXPORT",
    output_folder = "STRING_UI_OUTPUT_FOLDER",
    confirm = "STRING_UI_CONFIRM",
    language = "STRING_UI_LANGUAGE",
    debug = "STRING_UI_DEBUG",
    on = "STRING_UI_ON",
    off = "STRING_UI_OFF",
    noise_none = "STRING_UI_NOISE_NONE",
    noise_low = "STRING_UI_NOISE_LOW",
    noise_mid = "STRING_UI_NOISE_MID",
    noise_high = "STRING_UI_NOISE_HIGH",
    noise_max = "STRING_UI_NOISE_MAX",
    summary_noise = "STRING_UI_SUMMARY_NOISE",
    scale_custom = "STRING_UI_SCALE_CUSTOM",
    webp_lossless = "STRING_UI_WEBP_LOSSLESS",
    png_keep = "STRING_UI_PNG_KEEP",
    png_fast = "STRING_UI_PNG_FAST",
    png_balanced = "STRING_UI_PNG_BALANCED",
    png_high = "STRING_UI_PNG_HIGH",
    export_same = "STRING_UI_EXPORT_SAME",
    export_subfolder = "STRING_UI_EXPORT_SUBFOLDER",
    name_mode = "STRING_UI_NAME_MODE",
    name_default = "STRING_UI_NAME_DEFAULT",
    name_md5 = "STRING_UI_NAME_MD5",
    name_affix = "STRING_UI_NAME_AFFIX",
    affix_text = "STRING_UI_AFFIX_TEXT",
    affix_position = "STRING_UI_AFFIX_POSITION",
    affix_prefix = "STRING_UI_AFFIX_PREFIX",
    affix_suffix = "STRING_UI_AFFIX_SUFFIX",
    confirm_title = "STRING_TEXT_CONFIRM_TITLE",
    confirm_message = "STRING_TEXT_CONFIRM_MESSAGE",
    confirm_custom_scale_title = "STRING_TEXT_CONFIRM_CUSTOM_SCALE_TITLE",
    confirm_custom_scale_message = "STRING_TEXT_CONFIRM_CUSTOM_SCALE_MESSAGE",
    no_converter_title = "STRING_TEXT_NOCONVERTER_TITLE",
    no_converter_message = "STRING_TEXT_NOCONVERTER_MESSAGE",
    overwrite_title = "STRING_TEXT_OVERWRITE_TITLE",
    overwrite_message = "STRING_TEXT_OVERWRITE_MESSAGE",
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
    convert_encode_failed = "STRING_TEXT_CONVERT_ENCODE_FAILED",
    convert_image_too_large = "STRING_TEXT_CONVERT_IMAGE_TOO_LARGE",
}

#[cfg(test)]
mod tests {
    use super::*;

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
        for entry in &LANGUAGES {
            let (file, source) = (entry.file, entry.source);
            let mut strings = Strings::default();
            for (key, value) in parse(source) {
                assert!(strings.set(key, value), "{file}: unknown or invalid key {key}");
            }
        }
    }

    #[test]
    fn missing_keys_fall_back_to_english() {
        // Every bundled language is complete, so use a partial one, layered the way
        // `Language::strings` does it.
        let mut partial = Strings::default();
        apply(&mut partial, LANGUAGES[ENGLISH.index()].source);
        apply(&mut partial, "STRING_UI_SETTINGS=設定\n");
        assert_eq!(partial.settings, "設定");
        assert_eq!(partial.convert_error_title, "Conversion error");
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
        assert_eq!(Language::from_config(3).file_name(), "Chinese.ini");
        // Removed languages (4..=9) and other out-of-range values select English.
        for removed in 4..=9 {
            assert_eq!(Language::from_config(removed), Language::ENGLISH);
        }
        assert_eq!(Language::from_config(-5), Language::ENGLISH);
        assert_eq!(Language::from_index(4), None);
    }

    #[test]
    fn detects_os_language() {
        assert_eq!(Language::from_os_language("Korean").map(Language::index), Some(0));
        assert_eq!(Language::from_os_language("Japanese").map(Language::index), Some(2));
        assert_eq!(Language::from_os_language("Chinese").map(Language::index), Some(3));
        assert_eq!(Language::from_os_language("German"), None);
        assert_eq!(Language::from_os_language(""), None);
    }
}
