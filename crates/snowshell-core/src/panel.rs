//! What the settings panel shows: its tabs, the rows of each tab, the choices of
//! each drop-down list and the one-line summary on the settings bar.
//!
//! The Win32 window only draws this model and reports choices back through
//! [`apply`], so the rules stay testable here.

use crate::converter::ConverterKind;
use crate::encode::PngCompression;
use crate::locale::{Language, Strings};
use crate::settings::{
    AffixPosition, CUGAN_SCALE_RATIOS, Confirm, Export, Gpu, NameMode, Noise, OUTPUT_EXTENSIONS, Probe, Scale,
    Settings, Tta, VULKAN_SCALE_RATIOS,
};

/// JPG and lossy WebP qualities offered in the list (the saved value is added when
/// it is not one of them).
const QUALITY_PRESETS: [u8; 9] = [100, 95, 90, 85, 80, 75, 70, 60, 50];
/// List value of "lossless" in the WebP quality list.
const WEBP_LOSSLESS: i32 = -1;
/// Scale presets in list order (custom last).
const SCALE_ORDER: [Scale; 6] = [
    Scale::X1_0,
    Scale::X1_5,
    Scale::X1_6,
    Scale::X2_0,
    Scale::X4_0,
    Scale::Custom,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Convert,
    Output,
    General,
}

impl Tab {
    pub const ALL: [Self; 3] = [Self::Convert, Self::Output, Self::General];

    pub fn title(self, strings: &Strings) -> &str {
        match self {
            Self::Convert => &strings.tab_convert,
            Self::Output => &strings.tab_output,
            Self::General => &strings.tab_general,
        }
    }
}

/// A setting chosen from a drop-down list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Converter,
    Noise,
    Scale,
    /// Fixed custom ratios of the Vulkan converters.
    CustomRatio,
    Device,
    Tta,
    Format,
    /// JPG quality, WebP quality or PNG compression, after the format.
    Quality,
    Export,
    /// How output files are named.
    NameMode,
    Confirm,
    Language,
    Debug,
}

/// One row of the settings panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Choice(Field),
    /// Free custom ratio of waifu2x-converter-cpp / waifu2x-caffe.
    CustomRatioText,
    OutputDirName,
    /// Text added to output names.
    AffixText,
    /// Before or after the input name (two radio buttons).
    AffixPosition,
}

/// Rows of `tab` for the current settings.
pub fn rows(tab: Tab, settings: &Settings) -> Vec<Row> {
    use Field::*;
    match tab {
        Tab::Convert => {
            let mut rows = vec![Row::Choice(Converter), Row::Choice(Noise), Row::Choice(Scale)];
            if settings.scale() == self::Scale::Custom {
                rows.push(match custom_ratios(settings.converter()) {
                    Some(_) => Row::Choice(CustomRatio),
                    None => Row::CustomRatioText,
                });
            }
            rows.extend([Row::Choice(Device), Row::Choice(Tta)]);
            rows
        }
        Tab::Output => {
            let mut rows = vec![Row::Choice(Format)];
            if quality_kind(settings.output_ext()).is_some() {
                rows.push(Row::Choice(Quality));
            }
            rows.extend([
                Row::Choice(Export),
                Row::OutputDirName,
                Row::Choice(NameMode),
                Row::AffixText,
                Row::AffixPosition,
            ]);
            rows
        }
        Tab::General => vec![Row::Choice(Confirm), Row::Choice(Language), Row::Choice(Debug)],
    }
}

/// Label shown left of a row.
pub fn label<'a>(row: Row, settings: &Settings, strings: &'a Strings) -> &'a str {
    match row {
        Row::Choice(Field::Converter) => &strings.converter,
        Row::Choice(Field::Noise) => &strings.noise,
        Row::Choice(Field::Scale) => &strings.scale,
        Row::Choice(Field::CustomRatio) | Row::CustomRatioText => &strings.custom_scale,
        Row::Choice(Field::Device) => &strings.device,
        Row::Choice(Field::Tta) => &strings.tta,
        Row::Choice(Field::Format) => &strings.format,
        Row::Choice(Field::Quality) => match quality_kind(settings.output_ext()) {
            Some(QualityKind::Png) => &strings.png_compression,
            Some(QualityKind::Webp) => &strings.webp_quality,
            _ => &strings.jpeg_quality,
        },
        Row::Choice(Field::Export) => &strings.export,
        Row::OutputDirName => &strings.output_folder,
        Row::Choice(Field::NameMode) => &strings.name_mode,
        Row::AffixText => &strings.affix_text,
        Row::AffixPosition => &strings.affix_position,
        Row::Choice(Field::Confirm) => &strings.confirm,
        Row::Choice(Field::Language) => &strings.language,
        Row::Choice(Field::Debug) => &strings.debug,
    }
}

/// Items of a drop-down list: `(text, value)` in list order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choices {
    pub items: Vec<(String, i32)>,
    /// Value of the selected item.
    pub selected: i32,
    pub enabled: bool,
}

impl Choices {
    fn new(items: Vec<(String, i32)>, selected: i32) -> Self {
        Self {
            items,
            selected,
            enabled: true,
        }
    }

    fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// List position of the selected item.
    pub fn selected_index(&self) -> Option<usize> {
        self.items.iter().position(|&(_, value)| value == self.selected)
    }
}

/// Choices of `field`. `available` tells which converters can be selected.
pub fn choices(
    field: Field,
    settings: &Settings,
    strings: &Strings,
    available: impl Fn(ConverterKind) -> bool,
) -> Choices {
    let menu = settings.menu_state();
    let on_off = |on: bool| Choices::new(vec![(strings.on.clone(), 1), (strings.off.clone(), 0)], i32::from(on));
    match field {
        Field::Converter => {
            let current = settings.converter();
            let items = ConverterKind::ALL
                .into_iter()
                .filter(|&kind| available(kind) || Some(kind) == current)
                .map(|kind| (kind.display_name().to_owned(), kind.index() as i32))
                .collect();
            Choices::new(items, current.map_or(-1, |kind| kind.index() as i32))
        }
        Field::Noise => {
            let items = Noise::ALL
                .iter()
                .zip(menu.noise_items_enabled)
                .filter(|&(_, enabled)| enabled)
                .map(|(&noise, _)| (noise_text(noise, strings).to_owned(), noise.index() as i32))
                .collect();
            Choices::new(items, menu.noise_checked.index() as i32).enabled(menu.noise_enabled)
        }
        Field::Scale => {
            let items = SCALE_ORDER
                .into_iter()
                .filter(|scale| scale.allowed_for(settings.converter()))
                .map(|scale| {
                    let text = match scale.preset_ratio() {
                        Some(ratio) => format!("× {ratio}"),
                        None => strings.scale_custom.clone(),
                    };
                    (text, scale.index() as i32)
                })
                .collect();
            Choices::new(items, menu.scale_checked.index() as i32)
        }
        Field::CustomRatio => {
            let ratios = custom_ratios(settings.converter()).unwrap_or(&[]);
            let items = (0..).zip(ratios).map(|(i, ratio)| (format!("× {ratio}"), i)).collect();
            let selected = ratios
                .iter()
                .position(|&ratio| ratio == settings.custom_scale_ratio())
                .map_or(-1, |i| i as i32);
            Choices::new(items, selected)
        }
        Field::Device => {
            let items = vec![("GPU".to_owned(), Gpu::Gpu as i32), ("CPU".to_owned(), Gpu::Cpu as i32)];
            // The Vulkan converters always run on the GPU.
            let selected = if menu.gpu_enabled { menu.gpu_checked } else { Gpu::Gpu };
            Choices::new(items, selected as i32).enabled(menu.gpu_enabled)
        }
        Field::Tta => on_off(menu.tta_checked == Tta::Enabled).enabled(menu.tta_enabled),
        Field::Format => {
            let current = settings.output_ext();
            let mut items: Vec<_> = (0..)
                .zip(OUTPUT_EXTENSIONS)
                .map(|(i, ext)| (format_name(ext), i))
                .collect();
            let selected = match OUTPUT_EXTENSIONS
                .iter()
                .position(|&ext| ext.eq_ignore_ascii_case(current))
            {
                Some(i) => i as i32,
                None => {
                    // Another extension from config.ini stays selectable until changed.
                    let other = OUTPUT_EXTENSIONS.len() as i32;
                    items.push((format_name(current), other));
                    other
                }
            };
            Choices::new(items, selected)
        }
        Field::Quality => {
            let options = settings.encode_options();
            match quality_kind(settings.output_ext()) {
                Some(QualityKind::Png) => {
                    let items = vec![
                        (strings.png_keep.clone(), PngCompression::config_value(None)),
                        (
                            strings.png_fast.clone(),
                            PngCompression::config_value(Some(PngCompression::Fast)),
                        ),
                        (
                            strings.png_balanced.clone(),
                            PngCompression::config_value(Some(PngCompression::Balanced)),
                        ),
                        (
                            strings.png_high.clone(),
                            PngCompression::config_value(Some(PngCompression::High)),
                        ),
                    ];
                    Choices::new(items, PngCompression::config_value(options.png_compression))
                }
                Some(QualityKind::Jpeg) => {
                    Choices::new(quality_items(options.jpeg_quality), i32::from(options.jpeg_quality))
                }
                Some(QualityKind::Webp) => {
                    let mut items = vec![(strings.webp_lossless.clone(), WEBP_LOSSLESS)];
                    items.extend(quality_items(options.webp_quality));
                    let selected = if options.webp_lossless {
                        WEBP_LOSSLESS
                    } else {
                        i32::from(options.webp_quality)
                    };
                    Choices::new(items, selected)
                }
                None => Choices::new(Vec::new(), -1).enabled(false),
            }
        }
        Field::Export => Choices::new(
            vec![
                (strings.export_same.clone(), Export::SameFolder as i32),
                (strings.export_subfolder.clone(), Export::OutputFolder as i32),
            ],
            menu.export_checked as i32,
        ),
        Field::NameMode => Choices::new(
            vec![
                (strings.name_default.clone(), NameMode::Default as i32),
                (strings.name_md5.clone(), NameMode::Md5 as i32),
                (strings.name_affix.clone(), NameMode::Affix as i32),
            ],
            settings.name_mode() as i32,
        ),
        Field::Confirm => on_off(menu.confirm_checked == Confirm::Show),
        Field::Language => {
            let items = (0..Language::COUNT)
                .filter_map(Language::from_index)
                .map(|language| (language.native_name().to_owned(), language.index() as i32))
                .collect();
            Choices::new(items, menu.language_checked.index() as i32)
        }
        Field::Debug => on_off(menu.debug_checked),
    }
}

/// Applies the item with `value` chosen in `field`'s list. Returns whether a
/// setting changed.
pub fn apply(field: Field, value: i32, settings: &mut Settings, probe: &impl Probe) -> bool {
    let before = settings.clone();
    match field {
        Field::Converter => {
            if let Some(kind) = ConverterKind::from_index(value) {
                settings.select_converter(kind, probe);
            }
        }
        Field::Noise => {
            if let Some(noise) = Noise::from_index(value) {
                settings.set_noise(noise);
            }
        }
        Field::Scale => {
            if let Some(scale) = Scale::from_index(value).filter(|scale| scale.allowed_for(settings.converter())) {
                settings.set_scale(scale);
            }
        }
        Field::CustomRatio => {
            let ratio = custom_ratios(settings.converter()).and_then(|ratios| ratios.get(usize::try_from(value).ok()?));
            if let Some(ratio) = ratio {
                settings.set_custom_scale(ratio);
            }
        }
        Field::Device => {
            if let Some(gpu) = Gpu::from_index(value) {
                settings.set_gpu(gpu);
            }
        }
        Field::Tta => settings.set_tta(if value != 0 { Tta::Enabled } else { Tta::Disabled }),
        Field::Format => {
            if let Some(ext) = usize::try_from(value).ok().and_then(|i| OUTPUT_EXTENSIONS.get(i)) {
                settings.set_output_ext(ext);
            }
        }
        Field::Quality => {
            let mut options = settings.encode_options();
            match quality_kind(settings.output_ext()) {
                Some(QualityKind::Png) => options.png_compression = PngCompression::from_config(value),
                Some(QualityKind::Jpeg) => options.jpeg_quality = quality(value, options.jpeg_quality),
                Some(QualityKind::Webp) if value == WEBP_LOSSLESS => options.webp_lossless = true,
                Some(QualityKind::Webp) => {
                    options.webp_lossless = false;
                    options.webp_quality = quality(value, options.webp_quality);
                }
                None => {}
            }
            settings.set_encode_options(options);
        }
        Field::Export => {
            if let Some(export) = Export::from_index(value) {
                settings.set_export(export);
            }
        }
        Field::NameMode => {
            if let Some(mode) = NameMode::from_index(value) {
                settings.set_name_mode(mode);
            }
        }
        Field::Confirm => settings.set_confirm(if value != 0 { Confirm::Show } else { Confirm::Skip }),
        Field::Language => {
            if let Some(language) = usize::try_from(value).ok().and_then(Language::from_index) {
                settings.set_language(language);
            }
        }
        Field::Debug => settings.set_debug(value != 0),
    }
    *settings != before
}

/// Whether the affix text box and position buttons can be used.
pub fn affix_enabled(settings: &Settings) -> bool {
    settings.name_mode() == NameMode::Affix
}

/// The position buttons' texts and values, left to right.
pub fn affix_positions(strings: &Strings) -> [(&str, AffixPosition); 2] {
    [
        (&strings.affix_prefix, AffixPosition::Prefix),
        (&strings.affix_suffix, AffixPosition::Suffix),
    ]
}

/// Whether the custom ratio is typed in, i.e. the converter has no fixed list.
pub fn custom_ratio_is_text(settings: &Settings) -> bool {
    custom_ratios(settings.converter()).is_none()
}

/// Whether `text` is a usable custom ratio: a positive number.
pub fn valid_custom_ratio(text: &str) -> bool {
    text.trim()
        .parse::<f64>()
        .is_ok_and(|ratio| ratio.is_finite() && ratio > 0.0)
}

/// One line describing the current settings, e.g.
/// "waifu2x-ncnn-vulkan · ×2.0 · noise Medium · GPU · PNG".
pub fn summary(settings: &Settings, strings: &Strings) -> String {
    let menu = settings.menu_state();
    let mut parts = Vec::new();
    if let Some(kind) = settings.converter() {
        parts.push(kind.display_name().to_owned());
    }
    parts.push(format!("×{}", settings.scale_ratio()));
    if menu.noise_enabled {
        parts.push(format!(
            "{} {}",
            strings.summary_noise,
            noise_text(menu.noise_checked, strings)
        ));
    }
    let gpu = !menu.gpu_enabled || menu.gpu_checked == Gpu::Gpu;
    parts.push(if gpu { "GPU" } else { "CPU" }.to_owned());
    if menu.tta_checked == Tta::Enabled {
        parts.push("TTA".to_owned());
    }
    parts.push(format_name(settings.output_ext()));
    parts.join(" · ")
}

fn noise_text(noise: Noise, strings: &Strings) -> &str {
    match noise {
        Noise::None => &strings.noise_none,
        Noise::Low => &strings.noise_low,
        Noise::Mid => &strings.noise_mid,
        Noise::High => &strings.noise_high,
        Noise::VeryHigh => &strings.noise_max,
    }
}

fn custom_ratios(converter: Option<ConverterKind>) -> Option<&'static [&'static str]> {
    match converter {
        Some(ConverterKind::Vulkan) => Some(&VULKAN_SCALE_RATIOS),
        Some(ConverterKind::Cugan) => Some(&CUGAN_SCALE_RATIOS),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QualityKind {
    Png,
    Jpeg,
    Webp,
}

fn quality_kind(ext: &str) -> Option<QualityKind> {
    match ext.to_ascii_lowercase().as_str() {
        "png" => Some(QualityKind::Png),
        "jpg" | "jpeg" | "jpe" => Some(QualityKind::Jpeg),
        "webp" => Some(QualityKind::Webp),
        _ => None,
    }
}

fn format_name(ext: &str) -> String {
    if ext.eq_ignore_ascii_case("webp") {
        "WebP".to_owned()
    } else {
        ext.to_ascii_uppercase()
    }
}

/// Quality presets, plus `current` when it is not one of them, highest first.
fn quality_items(current: u8) -> Vec<(String, i32)> {
    let mut values = QUALITY_PRESETS.to_vec();
    if !values.contains(&current) {
        values.push(current);
        values.sort_unstable_by(|a, b| b.cmp(a));
    }
    values
        .into_iter()
        .map(|value| (value.to_string(), i32::from(value)))
        .collect()
}

fn quality(value: i32, fallback: u8) -> u8 {
    u8::try_from(value)
        .ok()
        .filter(|v| (1..=100).contains(v))
        .unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE_DIR: &str = r"C:\Snowshell";

    struct AllConverters;

    impl Probe for AllConverters {
        fn exe_available(&self, _: &str) -> bool {
            true
        }
        fn vulkan_available(&self) -> bool {
            true
        }
        fn cuda_available(&self) -> bool {
            true
        }
    }

    fn settings_for(kind: ConverterKind) -> Settings {
        let mut settings = Settings::new(EXE_DIR);
        settings.refresh_availability(&AllConverters);
        assert!(settings.select_converter(kind, &AllConverters));
        settings
    }

    fn texts(choices: &Choices) -> Vec<&str> {
        choices.items.iter().map(|(text, _)| text.as_str()).collect()
    }

    fn english() -> Strings {
        Language::ENGLISH.strings()
    }

    #[test]
    fn convert_tab_adds_custom_ratio_row() {
        let mut settings = settings_for(ConverterKind::Vulkan);
        settings.set_scale(Scale::X2_0);
        let convert = |s: &Settings| rows(Tab::Convert, s);
        assert_eq!(convert(&settings).len(), 5);
        settings.set_scale(Scale::Custom);
        assert_eq!(convert(&settings)[3], Row::Choice(Field::CustomRatio));

        let mut caffe = settings_for(ConverterKind::Caffe);
        caffe.set_custom_scale("1.25");
        assert_eq!(convert(&caffe)[3], Row::CustomRatioText);
        assert!(custom_ratio_is_text(&caffe));
    }

    #[test]
    fn scale_list_follows_converter() {
        let strings = english();
        let esrgan = settings_for(ConverterKind::Esrgan);
        let scale = choices(Field::Scale, &esrgan, &strings, |_| true);
        assert_eq!(texts(&scale), ["× 2.0", "× 4.0"]);
        assert_eq!(scale.selected, Scale::X4_0 as i32);

        let cpp = settings_for(ConverterKind::Cpp);
        let scale = choices(Field::Scale, &cpp, &strings, |_| true);
        assert_eq!(texts(&scale), ["× 1.0", "× 1.5", "× 1.6", "× 2.0", "× 4.0", "Custom"]);
    }

    #[test]
    fn disables_fields_the_converter_ignores() {
        let strings = english();
        let esrgan = settings_for(ConverterKind::Esrgan);
        assert!(!choices(Field::Noise, &esrgan, &strings, |_| true).enabled);
        let device = choices(Field::Device, &esrgan, &strings, |_| true);
        assert!(!device.enabled);
        assert_eq!(device.selected, Gpu::Gpu as i32);
        assert!(choices(Field::Device, &settings_for(ConverterKind::Cpp), &strings, |_| true).enabled);
    }

    #[test]
    fn cugan_hides_unsupported_noise_levels() {
        let mut cugan = settings_for(ConverterKind::Cugan);
        cugan.set_scale(Scale::X4_0);
        let noise = choices(Field::Noise, &cugan, &english(), |_| true);
        assert_eq!(texts(&noise), ["None", "Low", "Max"]);
    }

    #[test]
    fn converter_list_shows_available_ones() {
        let settings = settings_for(ConverterKind::Vulkan);
        let list = choices(Field::Converter, &settings, &english(), |kind| {
            kind == ConverterKind::Esrgan
        });
        assert_eq!(texts(&list), ["waifu2x-ncnn-vulkan", "realesrgan-vulkan"]);
        assert_eq!(list.selected_index(), Some(0));
    }

    #[test]
    fn quality_follows_format() {
        let strings = english();
        let mut settings = settings_for(ConverterKind::Vulkan);
        let label_of = |s: &Settings| label(Row::Choice(Field::Quality), s, &strings).to_owned();

        assert_eq!(label_of(&settings), "PNG compression");
        assert!(apply(Field::Quality, 2, &mut settings, &AllConverters));
        assert_eq!(
            settings.encode_options().png_compression,
            Some(PngCompression::Balanced)
        );

        assert!(apply(Field::Format, 1, &mut settings, &AllConverters));
        assert_eq!(settings.output_ext(), "jpg");
        assert_eq!(label_of(&settings), "JPG quality");
        let jpeg = choices(Field::Quality, &settings, &strings, |_| true);
        assert_eq!(jpeg.selected, 90);
        assert!(apply(Field::Quality, 75, &mut settings, &AllConverters));
        assert_eq!(settings.encode_options().jpeg_quality, 75);

        apply(Field::Format, 2, &mut settings, &AllConverters);
        let webp = choices(Field::Quality, &settings, &strings, |_| true);
        assert_eq!(webp.items[0].0, "Lossless");
        assert_eq!(webp.selected, WEBP_LOSSLESS);
        assert!(apply(Field::Quality, 80, &mut settings, &AllConverters));
        let options = settings.encode_options();
        assert!(!options.webp_lossless);
        assert_eq!(options.webp_quality, 80);
    }

    #[test]
    fn keeps_unlisted_values_selectable() {
        let mut settings = settings_for(ConverterKind::Vulkan);
        settings.set_output_ext("jpg");
        let mut options = settings.encode_options();
        options.jpeg_quality = 87;
        settings.set_encode_options(options);
        let jpeg = choices(Field::Quality, &settings, &english(), |_| true);
        assert_eq!(&texts(&jpeg)[2..5], ["90", "87", "85"]);
        assert_eq!(jpeg.selected_index(), Some(3));

        settings.set_output_ext("bmp");
        let format = choices(Field::Format, &settings, &english(), |_| true);
        assert_eq!(texts(&format), ["PNG", "JPG", "WebP", "BMP"]);
        assert_eq!(format.selected_index(), Some(3));
        assert!(!rows(Tab::Output, &settings).contains(&Row::Choice(Field::Quality)));
    }

    #[test]
    fn applies_toggles_and_custom_ratios() {
        let mut settings = settings_for(ConverterKind::Vulkan);
        assert!(apply(Field::Debug, 1, &mut settings, &AllConverters));
        assert!(settings.debug());
        assert!(!apply(Field::Debug, 1, &mut settings, &AllConverters));
        assert!(apply(Field::Confirm, 0, &mut settings, &AllConverters));
        assert_eq!(settings.confirm(), Confirm::Skip);
        assert!(apply(Field::Language, 2, &mut settings, &AllConverters));
        assert_eq!(settings.language().file_name(), "Japanese.ini");

        assert!(apply(Field::Scale, Scale::Custom as i32, &mut settings, &AllConverters));
        assert!(apply(Field::CustomRatio, 2, &mut settings, &AllConverters));
        assert_eq!(settings.scale_ratio(), "16.0");
        let ratio = choices(Field::CustomRatio, &settings, &english(), |_| true);
        assert_eq!(ratio.selected_index(), Some(2));
    }

    #[test]
    fn output_tab_offers_naming() {
        let strings = english();
        let mut settings = settings_for(ConverterKind::Vulkan);
        let output = rows(Tab::Output, &settings);
        assert_eq!(
            output[output.len() - 3..],
            [Row::Choice(Field::NameMode), Row::AffixText, Row::AffixPosition]
        );
        let mode = choices(Field::NameMode, &settings, &strings, |_| true);
        assert_eq!(texts(&mode), ["Default", "MD5 hash (Base64)", "Add text"]);
        assert_eq!(mode.selected_index(), Some(0));
        assert!(!affix_enabled(&settings));

        assert!(apply(
            Field::NameMode,
            NameMode::Affix as i32,
            &mut settings,
            &AllConverters
        ));
        assert!(affix_enabled(&settings));
        assert!(!apply(Field::NameMode, 9, &mut settings, &AllConverters));
        assert!(apply(
            Field::NameMode,
            NameMode::Md5 as i32,
            &mut settings,
            &AllConverters
        ));
        assert!(!affix_enabled(&settings));
        assert_eq!(
            affix_positions(&strings).map(|(text, _)| text),
            ["Before name", "After name"]
        );
    }

    #[test]
    fn summarizes_settings() {
        let strings = english();
        let mut settings = settings_for(ConverterKind::Vulkan);
        settings.set_scale(Scale::X2_0);
        assert_eq!(
            summary(&settings, &strings),
            "waifu2x-ncnn-vulkan · ×2.0 · noise Medium · GPU · PNG"
        );

        let mut esrgan = settings_for(ConverterKind::Esrgan);
        esrgan.set_scale(Scale::X2_0);
        esrgan.set_output_ext("webp");
        assert_eq!(
            summary(&esrgan, &strings),
            "realesrgan-vulkan · ×2.0 · GPU · TTA · WebP"
        );
    }

    #[test]
    fn validates_custom_ratios() {
        assert!(valid_custom_ratio(" 1.25 "));
        assert!(!valid_custom_ratio("0"));
        assert!(!valid_custom_ratio("abc"));
        assert!(!valid_custom_ratio("inf"));
    }
}
