//! User settings, their config.ini representation and the rules tying them to the
//! selected converter.
//!
//! The C++ version applied the converter rules in several places (the `set*`
//! functions and the menu `check*` functions, which also ran when a menu opened).
//! Here every change goes through [`Settings::normalize`], so the stored state is
//! always one the menus can show.

use crate::converter::{Backend, ConverterKind, JobOption, OutputNaming};
use crate::encode::{self, EncodeOptions, PngCompression};
use crate::locale::Language;
use crate::naming;

/// Ratios offered by the Vulkan custom-scale dialog.
pub const VULKAN_SCALE_RATIOS: [&str; 4] = ["4.0", "8.0", "16.0", "32.0"];
/// Ratios offered for Real-CUGAN (only the first Vulkan one, as in the C++ version).
pub const CUGAN_SCALE_RATIOS: [&str; 1] = ["4.0"];
/// Extensions offered in the output format combo box. config.ini may hold others.
pub const OUTPUT_EXTENSIONS: [&str; 3] = ["png", "jpg", "webp"];

const DEFAULT_SCALE_RATIO: &str = "1.6";
const DEFAULT_TILE_SIZE: i32 = 128;
const DEFAULT_OUTPUT_EXT: &str = "png";
const DEFAULT_OUTPUT_DIR_NAME: &str = "output";

macro_rules! config_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ }

        impl $name {
            /// In config.ini value / menu order.
            pub const ALL: &[Self] = &[$(Self::$variant),+];

            /// config.ini value and menu position.
            pub fn index(self) -> usize {
                self as usize
            }

            pub fn from_index(index: i32) -> Option<Self> {
                usize::try_from(index).ok().and_then(|i| Self::ALL.get(i).copied())
            }
        }
    };
}

config_enum!(
    /// Noise reduction level.
    Noise {
        None,
        Low,
        Mid,
        High,
        VeryHigh
    }
);
config_enum!(
    /// Scale preset. The order is the config.ini value; `Custom` comes before `X4_0`.
    Scale {
        X1_0,
        X1_5,
        X1_6,
        X2_0,
        Custom,
        X4_0
    }
);
config_enum!(
    /// Processor preference for waifu2x-converter-cpp / waifu2x-caffe.
    Gpu { Cpu, Gpu }
);
config_enum!(
    /// Test-time augmentation.
    Tta { Disabled, Enabled }
);
config_enum!(
    /// Where outputs are written.
    Export {
        SameFolder,
        OutputFolder
    }
);
config_enum!(
    /// How output files are named.
    NameMode { Default, Md5, Affix }
);
config_enum!(
    /// Where [`NameMode::Affix`] adds its text to the input name.
    AffixPosition { Prefix, Suffix }
);
config_enum!(
    /// Whether to ask before converting.
    Confirm { Show, Skip }
);

impl Noise {
    /// Converter `noise_level` (-1 = none).
    pub fn level(self) -> i32 {
        self as i32 - 1
    }
}

impl Scale {
    /// Ratio passed to the converter for a preset; `None` for `Custom`.
    pub fn preset_ratio(self) -> Option<&'static str> {
        match self {
            Self::X1_0 => Some("1.0"),
            Self::X1_5 => Some("1.5"),
            Self::X1_6 => Some("1.6"),
            Self::X2_0 => Some("2.0"),
            Self::X4_0 => Some("4.0"),
            Self::Custom => None,
        }
    }

    /// Whether `converter` supports this preset (the Scale menu greys out the rest).
    pub fn allowed_for(self, converter: Option<ConverterKind>) -> bool {
        use Scale::*;
        match converter {
            Some(ConverterKind::Esrgan) => matches!(self, X2_0 | X4_0),
            Some(ConverterKind::Vulkan) => matches!(self, X1_0 | X2_0 | X4_0 | Custom),
            Some(ConverterKind::Cugan) => matches!(self, X2_0 | X4_0 | Custom),
            _ => true,
        }
    }

    /// C++ `setScale`: an unsupported or invalid value becomes x4 for Real-ESRGAN and
    /// x2 otherwise.
    fn for_converter(value: i32, converter: Option<ConverterKind>) -> Self {
        match Self::from_index(value) {
            Some(scale) if scale.allowed_for(converter) => scale,
            _ if converter == Some(ConverterKind::Esrgan) => Self::X4_0,
            _ => Self::X2_0,
        }
    }
}

/// Reads values from config.ini.
pub trait ConfigSource {
    /// The raw value, or `None` when the key is absent.
    fn get(&self, section: &str, key: &str) -> Option<String>;
}

/// Checks the machine for converters and GPU runtimes.
pub trait Probe {
    /// The converter executable exists and is not a folder.
    fn exe_available(&self, exe_path: &str) -> bool;
    /// `vulkan-1.dll` can be loaded.
    fn vulkan_available(&self) -> bool;
    /// `nvcuda.dll` can be loaded.
    fn cuda_available(&self) -> bool;
}

/// One config.ini value to write: `(section, key, value)`.
pub type ConfigEntry = (&'static str, &'static str, String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    converter: Option<ConverterKind>,
    noise: Noise,
    scale: Scale,
    gpu: Gpu,
    tta: Tta,
    tile_size: i32,
    export: Export,
    confirm: Confirm,
    language: Language,
    debug: bool,
    /// Ratio used when `scale` is `Custom`.
    custom_scale_ratio: String,
    output_ext: String,
    encode: EncodeOptions,
    output_dir_name: String,
    name_mode: NameMode,
    affix_position: AffixPosition,
    /// Text added to the input name in [`NameMode::Affix`]; may be empty.
    affix_text: String,
    backends: [Backend; 5],
    available: [bool; 5],
    /// Top-left corner of the main window at the last exit, in screen pixels.
    window_pos: Option<(i32, i32)>,
}

impl Settings {
    /// Defaults for a first run, with converters in their default folders under `exe_dir`.
    pub fn new(exe_dir: &str) -> Self {
        Self {
            converter: None,
            noise: Noise::Mid,
            scale: Scale::X1_6,
            gpu: Gpu::Gpu,
            tta: Tta::Disabled,
            tile_size: DEFAULT_TILE_SIZE,
            export: Export::SameFolder,
            confirm: Confirm::Show,
            language: Language::ENGLISH,
            debug: false,
            custom_scale_ratio: DEFAULT_SCALE_RATIO.to_owned(),
            output_ext: DEFAULT_OUTPUT_EXT.to_owned(),
            encode: EncodeOptions::default(),
            output_dir_name: DEFAULT_OUTPUT_DIR_NAME.to_owned(),
            name_mode: NameMode::Default,
            affix_position: AffixPosition::Suffix,
            affix_text: String::new(),
            backends: ConverterKind::ALL.map(|kind| Backend {
                exe_path: format!("{exe_dir}\\{}", kind.default_exe()),
                ..Backend::default()
            }),
            available: [false; 5],
            window_pos: None,
        }
    }

    /// Reads config.ini (C++ `loadSetting`). `os_language` is the OS language's English
    /// name, used when no language is saved yet.
    pub fn load(config: &impl ConfigSource, exe_dir: &str, os_language: Option<&str>, probe: &impl Probe) -> Self {
        let mut settings = Self::new(exe_dir);
        let int = |key: &str| config.get("Snowshell", key).as_deref().and_then(parse_profile_int);
        let text = |key: &str| config.get("Snowshell", key);

        settings.noise = Noise::from_index(int("Noise").unwrap_or(2)).unwrap_or(Noise::None);
        let saved_scale = int("Scale").unwrap_or(Scale::X1_6 as i32);
        settings.gpu = Gpu::from_index(int("GPU").unwrap_or(1)).unwrap_or(Gpu::Cpu);
        settings.tta = if int("TTA") == Some(1) {
            Tta::Enabled
        } else {
            Tta::Disabled
        };
        settings.tile_size = int("TileSize").unwrap_or(DEFAULT_TILE_SIZE);
        settings.export = if int("Export") == Some(1) {
            Export::OutputFolder
        } else {
            Export::SameFolder
        };
        settings.output_ext = text("Extension").unwrap_or_else(|| DEFAULT_OUTPUT_EXT.to_owned());
        let defaults = EncodeOptions::default();
        settings.encode = EncodeOptions {
            jpeg_quality: int("JpegQuality").map_or(defaults.jpeg_quality, encode::clamp_quality),
            webp_lossless: int("WebpLossless").map_or(defaults.webp_lossless, |value| value != 0),
            webp_quality: int("WebpQuality").map_or(defaults.webp_quality, encode::clamp_quality),
            png_compression: int("PngCompression").and_then(PngCompression::from_config),
        };
        settings.confirm = if int("Confirm").unwrap_or(0) == 0 {
            Confirm::Show
        } else {
            Confirm::Skip
        };
        settings.language = match int("Lang") {
            Some(value) if value != -1 => Language::from_config(value),
            _ => os_language
                .and_then(Language::from_os_language)
                .unwrap_or(Language::ENGLISH),
        };
        settings.debug = int("Debug").unwrap_or(0) != 0;
        settings.custom_scale_ratio = text("ScaleRatio")
            .filter(|ratio| !ratio.is_empty())
            .unwrap_or_else(|| DEFAULT_SCALE_RATIO.to_owned());
        settings.output_dir_name = text("OutputDirName")
            .map(|name| name.trim().to_owned())
            .filter(|name| valid_output_dir_name(name))
            .unwrap_or_else(|| DEFAULT_OUTPUT_DIR_NAME.to_owned());
        settings.name_mode = int("NameMode")
            .and_then(NameMode::from_index)
            .unwrap_or(NameMode::Default);
        settings.affix_position = int("NameAffixPos")
            .and_then(AffixPosition::from_index)
            .unwrap_or(AffixPosition::Suffix);
        // Saved in quotes, which the profile API removes, so that leading and
        // trailing spaces survive.
        settings.affix_text = text("NameAffixText")
            .map(
                |text| match text.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) {
                    Some(unquoted) => unquoted.to_owned(),
                    None => text,
                },
            )
            .filter(|text| valid_affix_text(text))
            .unwrap_or_default();
        settings.window_pos = int("WindowX").zip(int("WindowY"));

        for (kind, backend) in ConverterKind::ALL.iter().zip(&mut settings.backends) {
            let key = kind.config_key();
            if let Some(exe_path) = config.get("Converter", key) {
                backend.exe_path = exe_path;
            }
            backend.model_dir = config.get("Model", key).unwrap_or_default();
            backend.custom_option = config.get("CustomOption", key).unwrap_or_default();
        }
        settings.refresh_availability(probe);

        let saved = int("ConverterNum").and_then(ConverterKind::from_index);
        if !saved.is_some_and(|kind| settings.select_converter(kind, probe)) {
            settings.select_default_converter(probe);
        }
        settings.scale = Scale::for_converter(saved_scale, settings.converter);
        settings.normalize();
        settings
    }

    /// Values to write to config.ini (C++ `saveSetting`).
    pub fn to_config(&self) -> Vec<ConfigEntry> {
        let mut entries = vec![
            (
                "Snowshell",
                "ConverterNum",
                self.converter.map_or(0, ConverterKind::index).to_string(),
            ),
            ("Snowshell", "Noise", self.noise.index().to_string()),
            ("Snowshell", "Scale", self.scale.index().to_string()),
            ("Snowshell", "GPU", self.gpu.index().to_string()),
            ("Snowshell", "TTA", self.tta.index().to_string()),
            ("Snowshell", "TileSize", self.tile_size.to_string()),
            ("Snowshell", "Export", self.export.index().to_string()),
            ("Snowshell", "Extension", self.output_ext.clone()),
            ("Snowshell", "JpegQuality", self.encode.jpeg_quality.to_string()),
            (
                "Snowshell",
                "WebpLossless",
                u8::from(self.encode.webp_lossless).to_string(),
            ),
            ("Snowshell", "WebpQuality", self.encode.webp_quality.to_string()),
            (
                "Snowshell",
                "PngCompression",
                PngCompression::config_value(self.encode.png_compression).to_string(),
            ),
            ("Snowshell", "Confirm", self.confirm.index().to_string()),
            ("Snowshell", "Lang", self.language.index().to_string()),
            ("Snowshell", "Debug", u8::from(self.debug).to_string()),
            ("Snowshell", "ScaleRatio", self.custom_scale_ratio.clone()),
            ("Snowshell", "OutputDirName", self.output_dir_name.clone()),
            ("Snowshell", "NameMode", self.name_mode.index().to_string()),
            ("Snowshell", "NameAffixPos", self.affix_position.index().to_string()),
            ("Snowshell", "NameAffixText", format!("\"{}\"", self.affix_text)),
        ];
        if let Some((x, y)) = self.window_pos {
            entries.push(("Snowshell", "WindowX", x.to_string()));
            entries.push(("Snowshell", "WindowY", y.to_string()));
        }
        for section in ["Converter", "Model", "CustomOption"] {
            for kind in ConverterKind::ALL {
                let backend = &self.backends[kind.index()];
                let value = match section {
                    "Converter" => &backend.exe_path,
                    "Model" => &backend.model_dir,
                    _ => &backend.custom_option,
                };
                entries.push((section, kind.config_key(), value.clone()));
            }
        }
        entries
    }

    /// Re-checks which converter executables exist.
    pub fn refresh_availability(&mut self, probe: &impl Probe) {
        for kind in ConverterKind::ALL {
            self.available[kind.index()] = probe.exe_available(&self.backends[kind.index()].exe_path);
        }
    }

    /// Switches to `kind` if its executable exists (C++ `setConverterNum`).
    pub fn select_converter(&mut self, kind: ConverterKind, probe: &impl Probe) -> bool {
        let available = probe.exe_available(&self.backends[kind.index()].exe_path);
        self.available[kind.index()] = available;
        if available {
            self.converter = Some(kind);
            self.normalize();
        }
        available
    }

    /// First-run choice: Vulkan waifu2x, Real-CUGAN, waifu2x-caffe (CUDA),
    /// Real-ESRGAN, then waifu2x-converter-cpp.
    fn select_default_converter(&mut self, probe: &impl Probe) {
        let vulkan = probe.vulkan_available();
        let cuda = probe.cuda_available();
        let order = [
            (ConverterKind::Vulkan, vulkan),
            (ConverterKind::Cugan, vulkan),
            (ConverterKind::Caffe, cuda),
            (ConverterKind::Esrgan, vulkan),
            (ConverterKind::Cpp, true),
        ];
        if let Some((kind, _)) = order
            .into_iter()
            .find(|&(kind, runtime)| runtime && self.available[kind.index()])
        {
            self.converter = Some(kind);
            self.normalize();
        }
    }

    /// Brings every setting in line with the selected converter.
    fn normalize(&mut self) {
        self.scale = Scale::for_converter(self.scale as i32, self.converter);
        let ratio = self.custom_scale_ratio.as_str();
        let ratio_allowed = match self.converter {
            Some(ConverterKind::Vulkan) => VULKAN_SCALE_RATIOS.contains(&ratio),
            Some(ConverterKind::Cugan) => CUGAN_SCALE_RATIOS.contains(&ratio),
            // Real-ESRGAN has no custom scale; its ratio is reset like in the C++ version.
            Some(ConverterKind::Esrgan) => false,
            _ => true,
        };
        if !ratio_allowed {
            self.custom_scale_ratio = "4.0".to_owned();
        }
        // Real-CUGAN has no medium/high denoise models at x4 or custom scales.
        if self.converter == Some(ConverterKind::Cugan)
            && matches!(self.scale, Scale::Custom | Scale::X4_0)
            && matches!(self.noise, Noise::Mid | Noise::High)
        {
            self.noise = Noise::Low;
        }
    }

    pub fn set_noise(&mut self, noise: Noise) {
        self.noise = noise;
        self.normalize();
    }

    pub fn set_scale(&mut self, scale: Scale) {
        self.scale = scale;
        self.normalize();
    }

    /// Selects the custom scale with `ratio`. Returns `false` (and changes nothing) for
    /// an empty ratio.
    pub fn set_custom_scale(&mut self, ratio: &str) -> bool {
        let ratio = ratio.trim();
        if ratio.is_empty() {
            return false;
        }
        self.custom_scale_ratio = ratio.to_owned();
        self.set_scale(Scale::Custom);
        true
    }

    pub fn set_gpu(&mut self, gpu: Gpu) {
        self.gpu = gpu;
    }

    /// Ignored while TTA is forced (Real-ESRGAN x2).
    pub fn set_tta(&mut self, tta: Tta) {
        if !self.force_tta() {
            self.tta = tta;
        }
    }

    pub fn set_export(&mut self, export: Export) {
        self.export = export;
    }

    pub fn set_confirm(&mut self, confirm: Confirm) {
        self.confirm = confirm;
    }

    pub fn set_debug(&mut self, debug: bool) {
        self.debug = debug;
    }

    pub fn set_language(&mut self, language: Language) {
        self.language = language;
    }

    pub fn set_output_ext(&mut self, ext: &str) {
        self.output_ext = ext.to_owned();
    }

    /// Sets the output folder name. Returns `false` (and changes nothing) for a name
    /// Windows cannot use as one folder (see [`valid_output_dir_name`]).
    pub fn set_output_dir_name(&mut self, name: &str) -> bool {
        let name = name.trim();
        if !valid_output_dir_name(name) {
            return false;
        }
        self.output_dir_name = name.to_owned();
        true
    }

    pub fn set_name_mode(&mut self, mode: NameMode) {
        self.name_mode = mode;
    }

    pub fn set_affix_position(&mut self, position: AffixPosition) {
        self.affix_position = position;
    }

    /// Sets the text added to output names. Returns `false` (and changes nothing)
    /// for text Windows cannot use in a file name (see [`valid_affix_text`]).
    pub fn set_affix_text(&mut self, text: &str) -> bool {
        if !valid_affix_text(text) {
            return false;
        }
        self.affix_text = text.to_owned();
        true
    }

    /// Qualities are clamped to 1..=100.
    pub fn set_window_pos(&mut self, x: i32, y: i32) {
        self.window_pos = Some((x, y));
    }

    pub fn set_encode_options(&mut self, options: EncodeOptions) {
        self.encode = EncodeOptions {
            jpeg_quality: options.jpeg_quality.clamp(1, 100),
            webp_quality: options.webp_quality.clamp(1, 100),
            ..options
        };
    }

    pub fn window_pos(&self) -> Option<(i32, i32)> {
        self.window_pos
    }

    pub fn converter(&self) -> Option<ConverterKind> {
        self.converter
    }

    pub fn noise(&self) -> Noise {
        self.noise
    }

    pub fn scale(&self) -> Scale {
        self.scale
    }

    pub fn gpu(&self) -> Gpu {
        self.gpu
    }

    pub fn tta(&self) -> Tta {
        self.tta
    }

    pub fn export(&self) -> Export {
        self.export
    }

    pub fn confirm(&self) -> Confirm {
        self.confirm
    }

    pub fn language(&self) -> Language {
        self.language
    }

    pub fn debug(&self) -> bool {
        self.debug
    }

    pub fn custom_scale_ratio(&self) -> &str {
        &self.custom_scale_ratio
    }

    pub fn output_ext(&self) -> &str {
        &self.output_ext
    }

    pub fn encode_options(&self) -> EncodeOptions {
        self.encode
    }

    pub fn output_dir_name(&self) -> &str {
        &self.output_dir_name
    }

    pub fn name_mode(&self) -> NameMode {
        self.name_mode
    }

    pub fn affix_position(&self) -> AffixPosition {
        self.affix_position
    }

    pub fn affix_text(&self) -> &str {
        &self.affix_text
    }

    /// How [`Self::job_for_input`] names outputs.
    pub fn output_naming(&self) -> OutputNaming {
        match self.name_mode {
            NameMode::Default => OutputNaming::Default,
            NameMode::Md5 => OutputNaming::Md5,
            NameMode::Affix => {
                let text = self.affix_text.clone();
                match self.affix_position {
                    AffixPosition::Prefix => OutputNaming::Affix {
                        prefix: text,
                        suffix: String::new(),
                    },
                    AffixPosition::Suffix => OutputNaming::Affix {
                        prefix: String::new(),
                        suffix: text,
                    },
                }
            }
        }
    }

    /// Whether a file converted next to its input keeps the input's name (no text
    /// is added), so the output can replace the input or another file.
    pub fn warns_overwrite(&self) -> bool {
        self.name_mode == NameMode::Affix && self.affix_text.is_empty() && self.export == Export::SameFolder
    }

    pub fn backend(&self, kind: ConverterKind) -> &Backend {
        &self.backends[kind.index()]
    }

    pub fn is_available(&self, kind: ConverterKind) -> bool {
        self.available[kind.index()]
    }

    /// Real-ESRGAN x2 always runs with TTA (see `converter::esrgan_options`).
    pub fn force_tta(&self) -> bool {
        self.converter == Some(ConverterKind::Esrgan) && self.scale == Scale::X2_0
    }

    /// Ratio passed to the converter.
    pub fn scale_ratio(&self) -> &str {
        self.scale.preset_ratio().unwrap_or(&self.custom_scale_ratio)
    }

    /// Job settings for one input file (C++ `Execute`, before folder handling).
    /// `cuda` tells whether waifu2x-caffe can use the GPU.
    pub fn job_for_input(&self, input: &str, cuda: bool) -> JobOption {
        let output_folder = (self.export == Export::OutputFolder).then(|| {
            let folder = naming::parent(input).unwrap_or(input);
            format!("{folder}\\{}", self.output_dir_name)
        });
        JobOption {
            input: input.to_owned(),
            noise_level: self.noise.level(),
            scale_ratio: self.scale_ratio().to_owned(),
            tta: self.tta == Tta::Enabled || self.force_tta(),
            tile_size: self.tile_size,
            force_cpu: self.gpu == Gpu::Cpu || (self.converter == Some(ConverterKind::Caffe) && !cuda),
            output_ext: self.output_ext.clone(),
            encoding: self.encode.encoding_for(&self.output_ext),
            output_folder,
            no_label: false,
            preserve_existing_output: self.export == Export::OutputFolder,
            naming: self.output_naming(),
            debug: self.debug,
        }
    }

    /// Enabled/checked state of every menu item.
    pub fn menu_state(&self) -> MenuState {
        let cugan_limited =
            self.converter == Some(ConverterKind::Cugan) && matches!(self.scale, Scale::Custom | Scale::X4_0);
        MenuState {
            noise_enabled: self.converter != Some(ConverterKind::Esrgan),
            noise_items_enabled: std::array::from_fn(|i| {
                !(cugan_limited && matches!(Noise::ALL[i], Noise::Mid | Noise::High))
            }),
            noise_checked: self.noise,
            scale_items_enabled: std::array::from_fn(|i| Scale::ALL[i].allowed_for(self.converter)),
            scale_checked: self.scale,
            gpu_enabled: !self.converter.is_some_and(ConverterKind::uses_vulkan),
            gpu_checked: self.gpu,
            tta_enabled: !self.force_tta(),
            tta_checked: if self.force_tta() { Tta::Enabled } else { self.tta },
            export_checked: self.export,
            confirm_checked: self.confirm,
            debug_checked: self.debug,
            language_checked: self.language,
            converter_checked: self.converter,
        }
    }
}

/// Enabled/checked state of the menus, derived from [`Settings`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuState {
    pub noise_enabled: bool,
    /// Indexed like [`Noise::ALL`].
    pub noise_items_enabled: [bool; 5],
    pub noise_checked: Noise,
    /// Indexed like [`Scale::ALL`].
    pub scale_items_enabled: [bool; 6],
    pub scale_checked: Scale,
    pub gpu_enabled: bool,
    pub gpu_checked: Gpu,
    pub tta_enabled: bool,
    pub tta_checked: Tta,
    pub export_checked: Export,
    pub confirm_checked: Confirm,
    pub debug_checked: bool,
    pub language_checked: Language,
    pub converter_checked: Option<ConverterKind>,
}

/// Longest output folder name (a path component on NTFS).
const MAX_DIR_NAME_LENGTH: usize = 255;
/// Longest text added to output names, leaving room for the input name.
pub const MAX_AFFIX_LENGTH: usize = 64;

/// Characters Windows forbids in file and folder names.
fn forbidden_name_char(c: char) -> bool {
    c.is_control() || r#"<>:"/\|?*"#.contains(c)
}

/// Whether `text` can be added to a file name: empty, or up to
/// [`MAX_AFFIX_LENGTH`] UTF-16 units without characters Windows forbids.
pub fn valid_affix_text(text: &str) -> bool {
    text.encode_utf16().count() <= MAX_AFFIX_LENGTH && !text.chars().any(forbidden_name_char)
}

/// Whether `name` can be the name of one folder next to the input: not empty, no
/// path separators or other characters Windows forbids, no trailing dot or space,
/// not `.`/`..` and not a reserved device name such as `CON` or `COM1`.
pub fn valid_output_dir_name(name: &str) -> bool {
    const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    if name.is_empty() || name.encode_utf16().count() > MAX_DIR_NAME_LENGTH || name.ends_with(['.', ' ']) {
        return false;
    }
    if name.chars().any(forbidden_name_char) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|rest| {
            matches!(
                rest,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    };
    !(RESERVED.contains(&stem.as_str()) || numbered("COM") || numbered("LPT"))
}

/// Integer value of a config.ini entry: optional sign and leading digits after
/// whitespace, like `GetPrivateProfileIntW`. Non-numeric text counts as absent.
pub fn parse_profile_int(text: &str) -> Option<i32> {
    let text = text.trim_start();
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    let value: i64 = digits[..end].parse().ok()?;
    i32::try_from(if negative { -value } else { value }).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const EXE_DIR: &str = r"C:\Snowshell";

    #[derive(Default)]
    struct Config(HashMap<(String, String), String>);

    impl Config {
        fn with(mut self, section: &str, key: &str, value: &str) -> Self {
            self.0.insert((section.to_owned(), key.to_owned()), value.to_owned());
            self
        }
        fn snowshell(self, key: &str, value: &str) -> Self {
            self.with("Snowshell", key, value)
        }
    }

    impl ConfigSource for Config {
        fn get(&self, section: &str, key: &str) -> Option<String> {
            self.0.get(&(section.to_owned(), key.to_owned())).cloned()
        }
    }

    /// Converters whose default executable exists, plus GPU runtimes.
    struct Machine {
        converters: Vec<ConverterKind>,
        vulkan: bool,
        cuda: bool,
    }

    impl Machine {
        fn with(converters: &[ConverterKind]) -> Self {
            Self {
                converters: converters.to_vec(),
                vulkan: true,
                cuda: true,
            }
        }
    }

    impl Probe for Machine {
        fn exe_available(&self, exe_path: &str) -> bool {
            self.converters
                .iter()
                .any(|kind| exe_path == format!("{EXE_DIR}\\{}", kind.default_exe()))
        }
        fn vulkan_available(&self) -> bool {
            self.vulkan
        }
        fn cuda_available(&self) -> bool {
            self.cuda
        }
    }

    fn all_converters() -> Machine {
        Machine::with(&ConverterKind::ALL)
    }

    fn load(config: Config, machine: &Machine) -> Settings {
        Settings::load(&config, EXE_DIR, None, machine)
    }

    #[test]
    fn first_run_prefers_vulkan_and_normalizes_defaults() {
        let settings = Settings::load(&Config::default(), EXE_DIR, Some("Korean"), &all_converters());
        assert_eq!(settings.converter(), Some(ConverterKind::Vulkan));
        // Default x1.6 is not available for Vulkan.
        assert_eq!(settings.scale(), Scale::X2_0);
        assert_eq!(settings.custom_scale_ratio(), "4.0");
        assert_eq!(settings.noise(), Noise::Mid);
        assert_eq!(settings.language().index(), 0);
        assert_eq!(
            settings.backend(ConverterKind::Cpp).exe_path,
            r"C:\Snowshell\waifu2x-converter\waifu2x-converter-cpp.exe"
        );
    }

    #[test]
    fn first_run_without_known_os_language_is_english() {
        let settings = Settings::load(&Config::default(), EXE_DIR, Some("French"), &all_converters());
        assert_eq!(settings.language(), Language::ENGLISH);
    }

    #[test]
    fn default_converter_order() {
        use ConverterKind::*;
        let pick = |machine: Machine| load(Config::default(), &machine).converter();
        assert_eq!(pick(Machine::with(&[Cpp, Caffe, Cugan, Esrgan])), Some(Cugan));
        assert_eq!(pick(Machine::with(&[Cpp, Caffe, Esrgan])), Some(Caffe));
        assert_eq!(
            pick(Machine {
                cuda: false,
                ..Machine::with(&[Cpp, Caffe, Esrgan])
            }),
            Some(Esrgan)
        );
        assert_eq!(
            pick(Machine {
                vulkan: false,
                cuda: false,
                ..all_converters()
            }),
            Some(Cpp)
        );
        assert_eq!(pick(Machine::with(&[])), None);
    }

    #[test]
    fn saved_converter_wins_when_available() {
        let settings = load(Config::default().snowshell("ConverterNum", "0"), &all_converters());
        assert_eq!(settings.converter(), Some(ConverterKind::Cpp));
        assert_eq!(settings.scale(), Scale::X1_6);
        // Unavailable: falls back to the default order.
        let settings = load(
            Config::default().snowshell("ConverterNum", "1"),
            &Machine::with(&[ConverterKind::Cpp]),
        );
        assert_eq!(settings.converter(), Some(ConverterKind::Cpp));
    }

    #[test]
    fn esrgan_keeps_x2_and_x4_only() {
        let config = |scale: &str| {
            Config::default()
                .snowshell("ConverterNum", "4")
                .snowshell("Scale", scale)
        };
        assert_eq!(load(config("3"), &all_converters()).scale(), Scale::X2_0);
        assert_eq!(load(config("5"), &all_converters()).scale(), Scale::X4_0);
        assert_eq!(load(config("2"), &all_converters()).scale(), Scale::X4_0);
        assert_eq!(load(config("99"), &all_converters()).scale(), Scale::X4_0);
    }

    #[test]
    fn invalid_values_fall_back_like_the_cpp_version() {
        let config = Config::default()
            .snowshell("ConverterNum", "0")
            .snowshell("Noise", "9")
            .snowshell("Scale", "-3")
            .snowshell("GPU", "5")
            .snowshell("TTA", "2")
            .snowshell("Export", "7")
            .snowshell("Confirm", "3")
            .snowshell("Lang", "42")
            .snowshell("ScaleRatio", "");
        let settings = load(config, &all_converters());
        assert_eq!(settings.noise(), Noise::None);
        assert_eq!(settings.scale(), Scale::X2_0);
        assert_eq!(settings.gpu(), Gpu::Cpu);
        assert_eq!(settings.tta(), Tta::Disabled);
        assert_eq!(settings.export(), Export::SameFolder);
        assert_eq!(settings.confirm(), Confirm::Skip);
        assert_eq!(settings.language(), Language::ENGLISH);
        assert_eq!(settings.custom_scale_ratio(), "1.6");
    }

    #[test]
    fn vulkan_custom_ratio_must_be_offered() {
        let config = Config::default().snowshell("ConverterNum", "2").snowshell("Scale", "4");
        let settings = load(config.snowshell("ScaleRatio", "1.6"), &all_converters());
        assert_eq!(settings.scale(), Scale::Custom);
        assert_eq!(settings.scale_ratio(), "4.0");

        let config = Config::default().snowshell("ConverterNum", "2").snowshell("Scale", "4");
        let settings = load(config.snowshell("ScaleRatio", "16.0"), &all_converters());
        assert_eq!(settings.scale_ratio(), "16.0");
    }

    #[test]
    fn cugan_limits_noise_at_high_scales() {
        let mut settings = load(Config::default().snowshell("ConverterNum", "3"), &all_converters());
        settings.set_scale(Scale::X2_0);
        settings.set_noise(Noise::High);
        assert_eq!(settings.noise(), Noise::High);
        settings.set_scale(Scale::X4_0);
        assert_eq!(settings.noise(), Noise::Low);
        settings.set_noise(Noise::VeryHigh);
        assert_eq!(settings.noise(), Noise::VeryHigh);
        let menu = settings.menu_state();
        assert_eq!(menu.noise_items_enabled, [true, true, false, false, true]);
    }

    #[test]
    fn round_trips_through_config() {
        let mut settings = load(Config::default().snowshell("ConverterNum", "1"), &all_converters());
        settings.set_noise(Noise::VeryHigh);
        settings.set_custom_scale("1.25");
        settings.set_gpu(Gpu::Cpu);
        settings.set_tta(Tta::Enabled);
        settings.set_export(Export::OutputFolder);
        settings.set_confirm(Confirm::Skip);
        settings.set_debug(true);
        settings.set_language(Language::from_config(3));
        settings.set_output_ext("webp");
        settings.set_name_mode(NameMode::Affix);
        settings.set_affix_position(AffixPosition::Prefix);
        assert!(settings.set_affix_text("hq "));
        settings.set_encode_options(EncodeOptions {
            jpeg_quality: 75,
            webp_lossless: false,
            webp_quality: 60,
            png_compression: Some(PngCompression::High),
        });
        settings.set_window_pos(-1280, 64);

        let mut config = Config::default();
        for (section, key, value) in settings.to_config() {
            config = config.with(section, key, &value);
        }
        assert_eq!(load(config, &all_converters()), settings);
    }

    #[test]
    fn window_position_needs_both_coordinates() {
        assert_eq!(load(Config::default(), &all_converters()).window_pos(), None);
        let half = Config::default().snowshell("WindowX", "100");
        assert_eq!(load(half, &all_converters()).window_pos(), None);
        let both = Config::default()
            .snowshell("WindowX", "-100")
            .snowshell("WindowY", "200");
        assert_eq!(load(both, &all_converters()).window_pos(), Some((-100, 200)));
    }

    #[test]
    fn reads_encode_options() {
        let defaults = load(Config::default(), &all_converters());
        assert_eq!(defaults.encode_options(), EncodeOptions::default());

        let config = Config::default()
            .snowshell("JpegQuality", "0")
            .snowshell("WebpLossless", "0")
            .snowshell("WebpQuality", "250")
            .snowshell("PngCompression", "9");
        let options = load(config, &all_converters()).encode_options();
        assert_eq!(options.jpeg_quality, 1);
        assert!(!options.webp_lossless);
        assert_eq!(options.webp_quality, 100);
        assert_eq!(options.png_compression, None);
    }

    #[test]
    fn jobs_carry_the_output_encoding() {
        use crate::encode::Encoding;

        let mut settings = load(Config::default(), &all_converters());
        assert_eq!(settings.job_for_input(r"C:.png", false).encoding, None);
        settings.set_output_ext("jpg");
        assert_eq!(
            settings.job_for_input(r"C:.png", false).encoding,
            Some(Encoding::Jpeg { quality: 90 })
        );
        settings.set_output_ext("bmp");
        assert_eq!(settings.job_for_input(r"C:.png", false).encoding, None);
    }

    #[test]
    fn writes_the_cpp_keys() {
        let settings = Settings::new(EXE_DIR);
        let keys: Vec<_> = settings
            .to_config()
            .into_iter()
            .map(|(section, key, _)| format!("{section}/{key}"))
            .collect();
        assert_eq!(keys.len(), 20 + 3 * 5);
        assert!(keys.contains(&"Snowshell/ConverterNum".to_owned()));
        assert!(keys.contains(&"Converter/realesrgan-vulkan".to_owned()));
        assert!(keys.contains(&"CustomOption/waifu2x-caffe".to_owned()));
    }

    #[test]
    fn custom_paths_and_options_are_read() {
        let config = Config::default()
            .snowshell("ConverterNum", "0")
            .with("Converter", "waifu2x-converter-cpp", r"D:\w2x\w2x.exe")
            .with("Model", "waifu2x-converter-cpp", "models_rgb")
            .with("CustomOption", "waifu2x-converter-cpp", "-j 4");
        let settings = load(config, &all_converters());
        let backend = settings.backend(ConverterKind::Cpp);
        assert_eq!(backend.exe_path, r"D:\w2x\w2x.exe");
        assert_eq!(backend.model_dir, "models_rgb");
        assert_eq!(backend.custom_option, "-j 4");
        // The custom path does not exist on this machine, so Cpp is not selected.
        assert!(!settings.is_available(ConverterKind::Cpp));
        assert_eq!(settings.converter(), Some(ConverterKind::Vulkan));
    }

    #[test]
    fn unavailable_converter_is_not_selected() {
        let mut settings = load(Config::default(), &Machine::with(&[ConverterKind::Cpp]));
        assert!(!settings.select_converter(ConverterKind::Vulkan, &Machine::with(&[ConverterKind::Cpp])));
        assert_eq!(settings.converter(), Some(ConverterKind::Cpp));
    }

    #[test]
    fn esrgan_x2_forces_tta() {
        let mut settings = load(
            Config::default().snowshell("ConverterNum", "4").snowshell("Scale", "3"),
            &all_converters(),
        );
        assert!(settings.force_tta());
        settings.set_tta(Tta::Enabled);
        assert_eq!(settings.tta(), Tta::Disabled, "TTA menu is disabled while forced");
        let menu = settings.menu_state();
        assert!(!menu.tta_enabled);
        assert_eq!(menu.tta_checked, Tta::Enabled);
        assert!(settings.job_for_input(r"C:\a\b.png", true).tta);
    }

    #[test]
    fn scale_menu_matches_converter() {
        let enabled = |kind: u8| {
            let config = Config::default().snowshell("ConverterNum", &kind.to_string());
            load(config, &all_converters()).menu_state().scale_items_enabled
        };
        // Order: x1.0, x1.5, x1.6, x2.0, custom, x4.0
        assert_eq!(enabled(0), [true; 6]);
        assert_eq!(enabled(2), [true, false, false, true, true, true]);
        assert_eq!(enabled(3), [false, false, false, true, true, true]);
        assert_eq!(enabled(4), [false, false, false, true, false, true]);
    }

    #[test]
    fn menus_disabled_per_converter() {
        let menu = |kind: u8| {
            load(
                Config::default().snowshell("ConverterNum", &kind.to_string()),
                &all_converters(),
            )
            .menu_state()
        };
        assert!(menu(0).gpu_enabled && menu(1).gpu_enabled);
        assert!(!menu(2).gpu_enabled && !menu(3).gpu_enabled && !menu(4).gpu_enabled);
        assert!(menu(3).noise_enabled);
        assert!(!menu(4).noise_enabled);
        assert_eq!(menu(1).converter_checked, Some(ConverterKind::Caffe));
    }

    #[test]
    fn job_for_input() {
        let config = Config::default()
            .snowshell("ConverterNum", "1")
            .snowshell("Export", "1")
            .snowshell("GPU", "1");
        let settings = load(config, &all_converters());
        let job = settings.job_for_input(r"C:\pics\cat.png", false);
        assert_eq!(job.output_folder.as_deref(), Some(r"C:\pics\output"));
        assert!(job.preserve_existing_output);
        assert!(job.force_cpu, "waifu2x-caffe without CUDA runs on the CPU");
        assert_eq!(job.noise_level, 1);
        assert_eq!(job.scale_ratio, "1.6");
        assert!(!settings.job_for_input(r"C:\pics\cat.png", true).force_cpu);
    }

    #[test]
    fn reads_and_validates_naming() {
        let defaults = load(Config::default(), &all_converters());
        assert_eq!(defaults.name_mode(), NameMode::Default);
        assert_eq!(defaults.affix_position(), AffixPosition::Suffix);
        assert_eq!(defaults.affix_text(), "");

        let config = Config::default()
            .snowshell("NameMode", "7")
            .snowshell("NameAffixPos", "-1")
            .snowshell("NameAffixText", "a|b");
        let settings = load(config, &all_converters());
        assert_eq!(settings.name_mode(), NameMode::Default);
        assert_eq!(settings.affix_position(), AffixPosition::Suffix);
        assert_eq!(settings.affix_text(), "");

        let mut settings = Settings::new(EXE_DIR);
        for good in ["", " ", "_x2", "결과 ", "a.b"] {
            assert!(settings.set_affix_text(good), "{good:?}");
        }
        for bad in ["a/b", "a\\b", "x:", "what?", "\t", &"a".repeat(MAX_AFFIX_LENGTH + 1)] {
            assert!(!settings.set_affix_text(bad), "{bad:?}");
        }
        assert_eq!(settings.affix_text(), "a.b");
    }

    #[test]
    fn jobs_carry_the_naming() {
        let mut settings = load(Config::default(), &all_converters());
        assert_eq!(
            settings.job_for_input(r"C:\a\b.png", true).naming,
            OutputNaming::Default
        );
        settings.set_name_mode(NameMode::Md5);
        assert_eq!(settings.job_for_input(r"C:\a\b.png", true).naming, OutputNaming::Md5);

        settings.set_name_mode(NameMode::Affix);
        settings.set_affix_text("_up");
        let suffix = OutputNaming::Affix {
            prefix: String::new(),
            suffix: "_up".to_owned(),
        };
        assert_eq!(settings.job_for_input(r"C:\a\b.png", true).naming, suffix);
        settings.set_affix_position(AffixPosition::Prefix);
        let prefix = OutputNaming::Affix {
            prefix: "_up".to_owned(),
            suffix: String::new(),
        };
        assert_eq!(settings.job_for_input(r"C:\a\b.png", true).naming, prefix);
    }

    #[test]
    fn warns_when_the_output_keeps_the_input_name() {
        let mut settings = Settings::new(EXE_DIR);
        assert!(!settings.warns_overwrite(), "default naming adds labels");
        settings.set_name_mode(NameMode::Affix);
        assert!(settings.warns_overwrite());
        settings.set_affix_text("_up");
        assert!(!settings.warns_overwrite());
        settings.set_affix_text("");
        settings.set_export(Export::OutputFolder);
        assert!(!settings.warns_overwrite(), "the output folder is separate");
        settings.set_export(Export::SameFolder);
        settings.set_name_mode(NameMode::Md5);
        assert!(!settings.warns_overwrite());
    }

    #[test]
    fn rejects_empty_custom_scale() {
        let mut settings = Settings::new(EXE_DIR);
        assert!(!settings.set_custom_scale("  "));
        assert_eq!(settings.scale(), Scale::X1_6);
    }

    #[test]
    fn parses_profile_ints() {
        assert_eq!(parse_profile_int("12"), Some(12));
        assert_eq!(parse_profile_int("  -1"), Some(-1));
        assert_eq!(parse_profile_int("+3x"), Some(3));
        assert_eq!(parse_profile_int("abc"), None);
        assert_eq!(parse_profile_int(""), None);
        assert_eq!(parse_profile_int("99999999999"), None);
    }

    #[test]
    fn validates_output_dir_names() {
        for good in ["output", "upscaled 2x", "결과", "a.b", "CONSOLE", "COM0", "LPT10"] {
            assert!(valid_output_dir_name(good), "{good}");
        }
        for bad in [
            "", "a/b", "a\\b", "x:", "what?", "dot.", "space ", "..", ".", "con", "Nul.txt", "com1", "LPT9",
        ] {
            assert!(!valid_output_dir_name(bad), "{bad}");
        }
    }

    #[test]
    fn sets_output_dir_name() {
        let mut settings = Settings::new(EXE_DIR);
        assert!(settings.set_output_dir_name("  done  "));
        assert_eq!(settings.output_dir_name(), "done");
        assert!(!settings.set_output_dir_name("a/b"));
        assert_eq!(settings.output_dir_name(), "done");

        let loaded = load(
            Config::default().snowshell("OutputDirName", "bad|name"),
            &all_converters(),
        );
        assert_eq!(loaded.output_dir_name(), "output");
        let loaded = load(Config::default().snowshell("OutputDirName", "big"), &all_converters());
        assert_eq!(loaded.output_dir_name(), "big");
    }
}
