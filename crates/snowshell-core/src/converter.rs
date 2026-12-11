//! Converter backends and their command lines.
//!
//! [`build_invocation`] ports the C++ `Converter_*::execute` functions: given a
//! queued job it produces the exact argument string passed to the backend and the
//! final output path. The argument string is raw text because the user's custom
//! option from config.ini is inserted verbatim (it may hold quotes or `--`).

use crate::cmdline::has_esrgan_model_option;
use crate::encode::Encoding;
use crate::naming;

/// Converter `noise_level` meaning "no noise reduction".
pub const NOISE_NONE: i32 = -1;

/// The supported backends. The order is the config.ini `ConverterNum` value and the
/// order of the Converter menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConverterKind {
    Cpp,
    Caffe,
    Vulkan,
    Cugan,
    Esrgan,
}

impl ConverterKind {
    pub const ALL: [Self; 5] = [Self::Cpp, Self::Caffe, Self::Vulkan, Self::Cugan, Self::Esrgan];

    /// config.ini `ConverterNum` / menu position.
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: i32) -> Option<Self> {
        usize::try_from(index).ok().and_then(|i| Self::ALL.get(i).copied())
    }

    /// Key used in the config.ini `[Converter]`, `[Model]` and `[CustomOption]` sections.
    pub fn config_key(self) -> &'static str {
        match self {
            Self::Cpp => "waifu2x-converter-cpp",
            Self::Caffe => "waifu2x-caffe",
            Self::Vulkan => "waifu2x-ncnn-vulkan",
            Self::Cugan => "realcugan-vulkan",
            Self::Esrgan => "realesrgan-vulkan",
        }
    }

    /// Default executable, relative to the Snowshell folder.
    pub fn default_exe(self) -> &'static str {
        match self {
            Self::Cpp => r"waifu2x-converter\waifu2x-converter-cpp.exe",
            Self::Caffe => r"waifu2x-caffe\waifu2x-caffe-cui.exe",
            Self::Vulkan => r"waifu2x-ncnn-vulkan\waifu2x-ncnn-vulkan.exe",
            Self::Cugan => r"realcugan-vulkan\realcugan-ncnn-vulkan.exe",
            Self::Esrgan => r"realesrgan-vulkan\realesrgan-ncnn-vulkan.exe",
        }
    }

    /// Name shown in the top-right corner of the main window.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Cpp => "waifu2x-converter-cpp",
            Self::Caffe => "waifu2x-caffe",
            Self::Vulkan => "waifu2x-ncnn-vulkan",
            Self::Cugan => "realcugan-vulkan",
            Self::Esrgan => "realesrgan-vulkan",
        }
    }

    /// Whether the backend runs on Vulkan (and so needs `vulkan-1.dll`).
    pub fn uses_vulkan(self) -> bool {
        matches!(self, Self::Vulkan | Self::Cugan | Self::Esrgan)
    }

    /// Suffix after the input name in output file names.
    fn output_suffix(self) -> &'static str {
        match self {
            Self::Cpp | Self::Caffe | Self::Vulkan => "_waifu2x",
            Self::Cugan => "_cugan",
            Self::Esrgan => "_esrgan",
        }
    }
}

/// Executable and per-backend options from config.ini.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Backend {
    pub exe_path: String,
    /// Model folder (`[Model]`); empty = backend default.
    pub model_dir: String,
    /// Extra arguments (`[CustomOption]`), inserted verbatim.
    pub custom_option: String,
}

impl Backend {
    /// The backend runs in its executable's folder (relative model paths resolve there).
    pub fn working_dir(&self) -> &str {
        naming::parent(&self.exe_path).unwrap_or("")
    }
}

/// How the output file is named.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum OutputNaming {
    /// `cat_png_waifu2x_noise1_scale_x2_0.png` next to the input, or `cat.png` in
    /// an output folder.
    #[default]
    Default,
    /// The MD5 digest of the finished output. The output path names the input
    /// (`cat.png`) until the worker renames it after hashing.
    Md5,
    /// The input name with text added: `{prefix}cat{suffix}.png`.
    Affix { prefix: String, suffix: String },
}

/// One queued conversion (C++ `ConvertOption`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobOption {
    /// Absolute input file path.
    pub input: String,
    /// -1 (none) to 3.
    pub noise_level: i32,
    /// Scale as passed to the backend, e.g. `2.0`.
    pub scale_ratio: String,
    pub tta: bool,
    /// Tile/block size; 0 or less = backend default.
    pub tile_size: i32,
    pub force_cpu: bool,
    /// Output extension without the dot.
    pub output_ext: String,
    /// Set when Snowshell encodes the output from a PNG the converter writes
    /// (see [`crate::encode`]); `None` = the converter writes the output itself.
    pub encoding: Option<Encoding>,
    /// When set, the output goes into this folder instead of next to the input.
    pub output_folder: Option<String>,
    /// Omit the `_noise1_scale_x2_0`-style labels from the output name.
    pub no_label: bool,
    /// Never overwrite: an existing output gets a `_1`, `_2`... suffix instead.
    pub preserve_existing_output: bool,
    pub naming: OutputNaming,
    /// Mirror backend output to a console window.
    pub debug: bool,
}

impl Default for JobOption {
    fn default() -> Self {
        Self {
            input: String::new(),
            noise_level: NOISE_NONE,
            scale_ratio: "1.0".to_owned(),
            tta: false,
            tile_size: 128,
            force_cpu: false,
            output_ext: "png".to_owned(),
            encoding: None,
            output_folder: None,
            no_label: false,
            preserve_existing_output: false,
            naming: OutputNaming::Default,
            debug: false,
        }
    }
}

/// A backend command line: the options (without the executable) and the output path,
/// which is passed last as `-o "<path>"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    /// Every argument before `-o`, each followed by a space.
    pub options: String,
    /// Final output path.
    pub output: String,
}

impl Invocation {
    /// The argument string writing to [`Self::output`].
    pub fn args(&self) -> String {
        self.args_with_output(&self.output)
    }

    /// The argument string writing to another path (the conversion first writes
    /// to a temporary file next to the output).
    pub fn args_with_output(&self, path: &str) -> String {
        format!("{}-o \"{path}\"", self.options)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvocationError {
    /// The input path has no folder part, so no output path can be derived.
    InputWithoutFolder,
}

impl std::fmt::Display for InvocationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InputWithoutFolder => f.write_str("the input path has no folder"),
        }
    }
}

impl std::error::Error for InvocationError {}

/// Builds the backend command line for `job`.
pub fn build_invocation(
    kind: ConverterKind,
    backend: &Backend,
    job: &JobOption,
) -> Result<Invocation, InvocationError> {
    let input = job.input.as_str();
    let last_separator = input.rfind(['\\', '/']).ok_or(InvocationError::InputWithoutFolder)?;

    let mut command = Command {
        args: format!("-i \"{input}\" "),
        name: naming::with_source_extension(input) + kind.output_suffix(),
        label: !job.no_label,
    };
    match kind {
        ConverterKind::Cpp | ConverterKind::Caffe => waifu2x_classic_options(kind, backend, job, &mut command),
        ConverterKind::Vulkan | ConverterKind::Cugan => ncnn_options(backend, job, &mut command),
        ConverterKind::Esrgan => esrgan_options(backend, job, &mut command),
    }

    let Command { mut args, name, .. } = command;
    let ext = &job.output_ext;
    let output = match (&job.naming, &job.output_folder) {
        // `[last_separator..]` keeps the leading separator of the file name.
        (OutputNaming::Default, Some(folder)) if job.preserve_existing_output => {
            format!("{folder}{}.{ext}", &naming::without_extension(input)[last_separator..])
        }
        (OutputNaming::Default, Some(folder)) => format!("{folder}{}.{ext}", &name[last_separator..]),
        (OutputNaming::Default, None) => format!("{name}.{ext}"),
        (custom, folder) => {
            let folder = folder.as_deref().unwrap_or(&input[..last_separator]);
            let stem = &naming::without_extension(input)[last_separator + 1..];
            let (prefix, suffix) = match custom {
                OutputNaming::Affix { prefix, suffix } => (prefix.as_str(), suffix.as_str()),
                _ => ("", ""),
            };
            format!("{folder}\\{prefix}{stem}{suffix}.{ext}")
        }
    };

    if !backend.model_dir.is_empty() {
        let flag = match kind {
            ConverterKind::Cpp => "--model-dir",
            ConverterKind::Caffe => "--model_dir",
            ConverterKind::Vulkan | ConverterKind::Cugan | ConverterKind::Esrgan => "-m",
        };
        args += &format!("{flag} \"{}\" ", backend.model_dir);
    }
    Ok(Invocation { options: args, output })
}

/// Argument string and output name under construction.
struct Command {
    args: String,
    /// Output path without extension.
    name: String,
    /// Whether option labels go into `name`.
    label: bool,
}

impl Command {
    fn arg(&mut self, text: &str) {
        self.args += text;
        self.args.push(' ');
    }

    fn label(&mut self, text: &str) {
        if self.label {
            self.name += text;
        }
    }

    fn custom_option(&mut self, backend: &Backend) {
        // The user can end it with `--` to make the backend ignore later options.
        if !backend.custom_option.is_empty() {
            self.arg(&backend.custom_option);
        }
    }
}

/// waifu2x-converter-cpp and waifu2x-caffe (same structure, different spellings).
fn waifu2x_classic_options(kind: ConverterKind, backend: &Backend, job: &JobOption, cmd: &mut Command) {
    let caffe = kind == ConverterKind::Caffe;
    let noise = job.noise_level;
    let scale = job.scale_ratio.as_str();

    cmd.custom_option(backend);
    if job.tile_size > 0 {
        cmd.arg(&format!(
            "{} {}",
            if caffe { "-c" } else { "--block-size" },
            job.tile_size
        ));
    }

    let mode = if noise == NOISE_NONE {
        "scale"
    } else if scale == "1.0" {
        "noise"
    } else if caffe {
        "noise_scale"
    } else {
        "noise-scale"
    };
    cmd.arg(&format!("-m {mode}"));

    if noise != NOISE_NONE {
        cmd.arg(&format!(
            "{} {noise}",
            if caffe { "--noise_level" } else { "--noise-level" }
        ));
        cmd.label(&format!("_noise{noise}"));
    }
    if scale != "1.0" || noise == NOISE_NONE {
        cmd.arg(&format!(
            "{} {scale}",
            if caffe { "--scale_ratio" } else { "--scale-ratio" }
        ));
        cmd.label(&format!("_scale_x{}", naming::scale_label(scale)));
    }
    if job.tta {
        cmd.arg("--tta 1");
        cmd.label("_tta_1");
    }
    if job.force_cpu {
        cmd.arg(if caffe { "-p cpu" } else { "--disable-gpu" });
    }
}

/// waifu2x-ncnn-vulkan and realcugan-ncnn-vulkan.
///
/// Unlike the classic converters, `-n` is always passed (`-n -1` = no denoise) and
/// the scale label keeps its dot (`_scale_x2.0`), as in the C++ version.
fn ncnn_options(backend: &Backend, job: &JobOption, cmd: &mut Command) {
    let noise = job.noise_level;
    let scale = job.scale_ratio.as_str();

    cmd.custom_option(backend);
    if job.tile_size > 0 {
        cmd.arg(&format!("-t {}", job.tile_size));
    }
    cmd.arg(&format!("-n {noise}"));
    cmd.label(&format!("_noise{noise}"));
    cmd.arg(&format!("-s {scale}"));
    if scale != "1" || noise == NOISE_NONE {
        cmd.label(&format!("_scale_x{scale}"));
    }
    if job.tta {
        cmd.arg("-x");
        cmd.label("_tta_1");
    }
}

/// realesrgan-ncnn-vulkan.
///
/// The model is chosen from the scale unless the custom option has its own `-n`.
/// x2 always runs with TTA: it avoids the bundled backend's RGBA x2 Vulkan failure.
/// The forced `-x` goes before the custom option so a `--` there cannot suppress it.
fn esrgan_options(backend: &Backend, job: &JobOption, cmd: &mut Command) {
    let scale = job.scale_ratio.as_str();
    let is_x2 = scale == "2.0" || scale == "2";

    if !has_esrgan_model_option(&backend.custom_option) {
        cmd.arg(if is_x2 {
            "-n realesr-animevideov3"
        } else {
            "-n realesrgan-x4plus-anime"
        });
    }
    if is_x2 {
        cmd.arg("-x");
    }
    cmd.custom_option(backend);
    if job.tile_size > 0 {
        cmd.arg(&format!("-t {}", job.tile_size));
    }
    cmd.arg(&format!("-s {scale}"));
    if scale != "1" || job.noise_level == NOISE_NONE {
        cmd.label(&format!("_scale_x{scale}"));
    }
    if job.tta || is_x2 {
        if !is_x2 {
            cmd.arg("-x");
        }
        cmd.label("_tta_1");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INPUT: &str = r"C:\pics\cat.png";

    fn job(noise_level: i32, scale: &str) -> JobOption {
        JobOption {
            input: INPUT.to_owned(),
            noise_level,
            scale_ratio: scale.to_owned(),
            ..JobOption::default()
        }
    }

    fn backend(model_dir: &str, custom_option: &str) -> Backend {
        Backend {
            exe_path: r"C:\Snowshell\conv\conv.exe".to_owned(),
            model_dir: model_dir.to_owned(),
            custom_option: custom_option.to_owned(),
        }
    }

    fn check(kind: ConverterKind, backend: &Backend, job: &JobOption, args: &str, output: &str) {
        let invocation = build_invocation(kind, backend, job).expect("invocation");
        assert_eq!(invocation.args(), args, "{kind:?} args");
        assert_eq!(invocation.output, output, "{kind:?} output");
    }

    #[test]
    fn cpp_noise_and_scale() {
        check(
            ConverterKind::Cpp,
            &backend("", ""),
            &job(1, "2.0"),
            r#"-i "C:\pics\cat.png" --block-size 128 -m noise-scale --noise-level 1 --scale-ratio 2.0 -o "C:\pics\cat_png_waifu2x_noise1_scale_x2_0.png""#,
            r"C:\pics\cat_png_waifu2x_noise1_scale_x2_0.png",
        );
    }

    #[test]
    fn cpp_noise_only_and_cpu() {
        let job = JobOption {
            force_cpu: true,
            tta: true,
            tile_size: 0,
            ..job(3, "1.0")
        };
        check(
            ConverterKind::Cpp,
            &backend(r"models_rgb", "-j 4"),
            &job,
            r#"-i "C:\pics\cat.png" -j 4 -m noise --noise-level 3 --tta 1 --disable-gpu --model-dir "models_rgb" -o "C:\pics\cat_png_waifu2x_noise3_tta_1.png""#,
            r"C:\pics\cat_png_waifu2x_noise3_tta_1.png",
        );
    }

    #[test]
    fn caffe_scale_only() {
        let job = JobOption {
            force_cpu: true,
            tta: true,
            tile_size: 0,
            ..job(NOISE_NONE, "1.6")
        };
        check(
            ConverterKind::Caffe,
            &backend(r"models\cunet", "-p cudnn"),
            &job,
            r#"-i "C:\pics\cat.png" -p cudnn -m scale --scale_ratio 1.6 --tta 1 -p cpu --model_dir "models\cunet" -o "C:\pics\cat_png_waifu2x_scale_x1_6_tta_1.png""#,
            r"C:\pics\cat_png_waifu2x_scale_x1_6_tta_1.png",
        );
    }

    #[test]
    fn caffe_noise_and_scale_uses_underscores() {
        check(
            ConverterKind::Caffe,
            &backend("", ""),
            &job(0, "2.0"),
            r#"-i "C:\pics\cat.png" -c 128 -m noise_scale --noise_level 0 --scale_ratio 2.0 -o "C:\pics\cat_png_waifu2x_noise0_scale_x2_0.png""#,
            r"C:\pics\cat_png_waifu2x_noise0_scale_x2_0.png",
        );
    }

    #[test]
    fn vulkan_labels_keep_the_dot() {
        let job = JobOption {
            output_ext: "webp".to_owned(),
            ..job(2, "2.0")
        };
        check(
            ConverterKind::Vulkan,
            &backend("models-cunet", ""),
            &job,
            r#"-i "C:\pics\cat.png" -t 128 -n 2 -s 2.0 -m "models-cunet" -o "C:\pics\cat_png_waifu2x_noise2_scale_x2.0.webp""#,
            r"C:\pics\cat_png_waifu2x_noise2_scale_x2.0.webp",
        );
    }

    #[test]
    fn vulkan_without_noise_passes_minus_one() {
        check(
            ConverterKind::Vulkan,
            &backend("", ""),
            &job(NOISE_NONE, "1.0"),
            r#"-i "C:\pics\cat.png" -t 128 -n -1 -s 1.0 -o "C:\pics\cat_png_waifu2x_noise-1_scale_x1.0.png""#,
            r"C:\pics\cat_png_waifu2x_noise-1_scale_x1.0.png",
        );
    }

    #[test]
    fn cugan_with_tta() {
        let job = JobOption {
            tta: true,
            ..job(0, "4.0")
        };
        check(
            ConverterKind::Cugan,
            &backend("", ""),
            &job,
            r#"-i "C:\pics\cat.png" -t 128 -n 0 -s 4.0 -x -o "C:\pics\cat_png_cugan_noise0_scale_x4.0_tta_1.png""#,
            r"C:\pics\cat_png_cugan_noise0_scale_x4.0_tta_1.png",
        );
    }

    #[test]
    fn esrgan_x2_selects_model_and_forces_tta() {
        check(
            ConverterKind::Esrgan,
            &backend("", ""),
            &job(1, "2.0"),
            r#"-i "C:\pics\cat.png" -n realesr-animevideov3 -x -t 128 -s 2.0 -o "C:\pics\cat_png_esrgan_scale_x2.0_tta_1.png""#,
            r"C:\pics\cat_png_esrgan_scale_x2.0_tta_1.png",
        );
    }

    #[test]
    fn esrgan_forced_tta_precedes_custom_ignore_rest() {
        check(
            ConverterKind::Esrgan,
            &backend("", "-g 0 --"),
            &job(1, "2"),
            r#"-i "C:\pics\cat.png" -n realesr-animevideov3 -x -g 0 -- -t 128 -s 2 -o "C:\pics\cat_png_esrgan_scale_x2_tta_1.png""#,
            r"C:\pics\cat_png_esrgan_scale_x2_tta_1.png",
        );
    }

    #[test]
    fn esrgan_x4_respects_custom_model() {
        let job = JobOption {
            tta: true,
            ..job(1, "4.0")
        };
        check(
            ConverterKind::Esrgan,
            &backend("models", "-n mymodel -g 0"),
            &job,
            r#"-i "C:\pics\cat.png" -n mymodel -g 0 -t 128 -s 4.0 -x -m "models" -o "C:\pics\cat_png_esrgan_scale_x4.0_tta_1.png""#,
            r"C:\pics\cat_png_esrgan_scale_x4.0_tta_1.png",
        );
    }

    #[test]
    fn esrgan_x4_default_model_without_tta() {
        check(
            ConverterKind::Esrgan,
            &backend("", ""),
            &job(1, "4.0"),
            r#"-i "C:\pics\cat.png" -n realesrgan-x4plus-anime -t 128 -s 4.0 -o "C:\pics\cat_png_esrgan_scale_x4.0.png""#,
            r"C:\pics\cat_png_esrgan_scale_x4.0.png",
        );
    }

    #[test]
    fn output_folder_with_preserve_drops_labels() {
        // "Output folder" export mode and folder drops: plain file name in the folder.
        let job = JobOption {
            output_folder: Some(r"C:\pics\output".to_owned()),
            preserve_existing_output: true,
            ..job(1, "2.0")
        };
        check(
            ConverterKind::Cpp,
            &backend("", ""),
            &job,
            r#"-i "C:\pics\cat.png" --block-size 128 -m noise-scale --noise-level 1 --scale-ratio 2.0 -o "C:\pics\output\cat.png""#,
            r"C:\pics\output\cat.png",
        );
    }

    #[test]
    fn output_folder_without_preserve_keeps_labels() {
        let job = JobOption {
            output_folder: Some(r"D:\out".to_owned()),
            ..job(1, "2.0")
        };
        let invocation = build_invocation(ConverterKind::Cpp, &backend("", ""), &job).unwrap();
        assert_eq!(invocation.output, r"D:\out\cat_png_waifu2x_noise1_scale_x2_0.png");
    }

    #[test]
    fn no_label_omits_labels() {
        let job = JobOption {
            no_label: true,
            tta: true,
            ..job(1, "2.0")
        };
        let invocation = build_invocation(ConverterKind::Vulkan, &backend("", ""), &job).unwrap();
        assert_eq!(invocation.output, r"C:\pics\cat_png_waifu2x.png");
    }

    #[test]
    fn affix_names_ignore_labels() {
        let affix = |prefix: &str, suffix: &str| OutputNaming::Affix {
            prefix: prefix.to_owned(),
            suffix: suffix.to_owned(),
        };
        let output = |job: JobOption| {
            build_invocation(ConverterKind::Vulkan, &backend("", ""), &job)
                .unwrap()
                .output
        };

        let same_folder = JobOption {
            naming: affix("up_", ""),
            ..job(1, "2.0")
        };
        assert_eq!(output(same_folder), r"C:\pics\up_cat.png");
        let in_folder = JobOption {
            naming: affix("", "_x2"),
            output_folder: Some(r"C:\pics\output".to_owned()),
            preserve_existing_output: true,
            ..job(1, "2.0")
        };
        assert_eq!(output(in_folder), r"C:\pics\output\cat_x2.png");
        let empty = JobOption {
            naming: affix("", ""),
            output_ext: "webp".to_owned(),
            ..job(1, "2.0")
        };
        assert_eq!(output(empty), r"C:\pics\cat.webp");
    }

    #[test]
    fn md5_output_starts_with_the_input_name() {
        let job = JobOption {
            naming: OutputNaming::Md5,
            output_folder: Some(r"D:\out".to_owned()),
            ..job(1, "2.0")
        };
        let invocation = build_invocation(ConverterKind::Cpp, &backend("", ""), &job).unwrap();
        assert_eq!(invocation.output, r"D:\out\cat.png");
    }

    #[test]
    fn redirects_output() {
        let invocation = build_invocation(ConverterKind::Vulkan, &backend("", ""), &job(1, "2.0")).unwrap();
        assert_eq!(
            invocation.args_with_output(r"C:\pics\snw1.tmp.png"),
            r#"-i "C:\pics\cat.png" -t 128 -n 1 -s 2.0 -o "C:\pics\snw1.tmp.png""#
        );
    }

    #[test]
    fn rejects_input_without_folder() {
        let job = JobOption {
            input: "cat.png".to_owned(),
            ..JobOption::default()
        };
        assert_eq!(
            build_invocation(ConverterKind::Cpp, &backend("", ""), &job),
            Err(InvocationError::InputWithoutFolder)
        );
    }

    #[test]
    fn backend_runs_in_exe_folder() {
        assert_eq!(backend("", "").working_dir(), r"C:\Snowshell\conv");
        assert_eq!(Backend::default().working_dir(), "");
    }

    #[test]
    fn converter_indices_round_trip() {
        for kind in ConverterKind::ALL {
            assert_eq!(ConverterKind::from_index(kind.index() as i32), Some(kind));
        }
        assert_eq!(ConverterKind::from_index(-1), None);
        assert_eq!(ConverterKind::from_index(5), None);
    }
}
