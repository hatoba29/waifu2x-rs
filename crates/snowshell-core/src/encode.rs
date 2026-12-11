//! Output encoding with the user's quality settings.
//!
//! Converters handle quality differently: the ncnn-vulkan family has no option
//! (JPEG at maximum quality, lossless WebP), waifu2x-converter-cpp and waifu2x-caffe
//! have options with different ranges and defaults. So when Snowshell encodes an
//! output itself, the converter writes a lossless PNG (which every converter
//! supports) and Snowshell encodes the final file from it.

use std::ffi::c_int;
use std::fmt;
use std::io::Cursor;

/// Extension of the file a converter writes when Snowshell encodes the output.
pub const INTERMEDIATE_EXTENSION: &str = "png";

pub const DEFAULT_JPEG_QUALITY: u8 = 90;
pub const DEFAULT_WEBP_QUALITY: u8 = 90;
/// Largest width and height of a WebP image.
pub const WEBP_MAX_DIMENSION: u32 = 16383;
/// Largest width and height of a JPEG image.
pub const JPEG_MAX_DIMENSION: u32 = 65535;

/// PNG compression level. Higher levels make smaller files more slowly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PngCompression {
    Fast,
    Balanced,
    High,
}

impl PngCompression {
    /// In config.ini order, starting at value 1 (0 keeps the converter's PNG).
    pub const ALL: [Self; 3] = [Self::Fast, Self::Balanced, Self::High];

    /// config.ini `PngCompression` value: 0 or out of range = keep the converter's PNG.
    pub fn from_config(value: i32) -> Option<Self> {
        let index = usize::try_from(value).ok()?.checked_sub(1)?;
        Self::ALL.get(index).copied()
    }

    pub fn config_value(compression: Option<Self>) -> i32 {
        compression.map_or(0, |level| level as i32 + 1)
    }

    fn to_png(self) -> png::Compression {
        match self {
            Self::Fast => png::Compression::Fast,
            Self::Balanced => png::Compression::Balanced,
            Self::High => png::Compression::High,
        }
    }
}

/// Quality settings for each output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodeOptions {
    /// 1 to 100.
    pub jpeg_quality: u8,
    pub webp_lossless: bool,
    /// 1 to 100, used when `webp_lossless` is off.
    pub webp_quality: u8,
    /// `None` keeps the PNG the converter wrote.
    pub png_compression: Option<PngCompression>,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            jpeg_quality: DEFAULT_JPEG_QUALITY,
            webp_lossless: true,
            webp_quality: DEFAULT_WEBP_QUALITY,
            png_compression: None,
        }
    }
}

impl EncodeOptions {
    /// How Snowshell encodes an output with extension `ext` (without the dot), or
    /// `None` when the converter writes it directly (other formats, or PNG without
    /// a compression setting).
    pub fn encoding_for(&self, ext: &str) -> Option<Encoding> {
        match ext.to_ascii_lowercase().as_str() {
            "png" => self.png_compression.map(Encoding::Png),
            "jpg" | "jpeg" | "jpe" => Some(Encoding::Jpeg {
                quality: self.jpeg_quality,
            }),
            "webp" => Some(Encoding::Webp {
                quality: (!self.webp_lossless).then_some(self.webp_quality),
            }),
            _ => None,
        }
    }
}

/// Clamps a config.ini quality value to 1..=100.
pub fn clamp_quality(value: i32) -> u8 {
    value.clamp(1, 100) as u8
}

/// Format and settings of an output Snowshell encodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Png(PngCompression),
    /// Transparent areas are composited onto white.
    Jpeg {
        quality: u8,
    },
    /// `None` = lossless.
    Webp {
        quality: Option<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// The converter output is not a PNG this module can read.
    Decode(String),
    /// The image is wider or taller than the format allows.
    TooLarge {
        width: u32,
        height: u32,
        limit: u32,
    },
    Encode(String),
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(error) => write!(f, "cannot read the converter's PNG output: {error}"),
            Self::TooLarge { width, height, limit } => {
                write!(
                    f,
                    "{width}x{height} exceeds the format's limit of {limit} pixels per side"
                )
            }
            Self::Encode(error) => write!(f, "cannot encode the output: {error}"),
        }
    }
}

impl std::error::Error for EncodeError {}

/// Encodes the PNG a converter wrote into the final output file.
pub fn encode(png_data: &[u8], encoding: Encoding) -> Result<Vec<u8>, EncodeError> {
    let image = Image::decode_png(png_data)?;
    match encoding {
        Encoding::Png(compression) => image.encode_png(compression),
        Encoding::Jpeg { quality } => image.encode_jpeg(quality),
        Encoding::Webp { quality } => image.encode_webp(quality),
    }
}

/// 8-bit RGB or RGBA pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Image {
    width: u32,
    height: u32,
    alpha: bool,
    data: Vec<u8>,
}

impl Image {
    fn decode_png(data: &[u8]) -> Result<Self, EncodeError> {
        let decode_error = |error: png::DecodingError| EncodeError::Decode(error.to_string());
        // Upscaled images easily exceed the default 64 MiB limit.
        let mut decoder = png::Decoder::new_with_limits(Cursor::new(data), png::Limits { bytes: usize::MAX });
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(decode_error)?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| EncodeError::Decode("image too large".to_owned()))?;
        let mut buffer = vec![0; size];
        let info = reader.next_frame(&mut buffer).map_err(decode_error)?;
        buffer.truncate(info.buffer_size());

        let (data, alpha) = match info.color_type {
            png::ColorType::Rgb => (buffer, false),
            png::ColorType::Rgba => (buffer, true),
            png::ColorType::Grayscale => (buffer.iter().flat_map(|&v| [v, v, v]).collect(), false),
            png::ColorType::GrayscaleAlpha => (
                buffer
                    .chunks_exact(2)
                    .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
                    .collect(),
                true,
            ),
            png::ColorType::Indexed => return Err(EncodeError::Decode("unexpanded palette".to_owned())),
        };
        let mut image = Self {
            width: info.width,
            height: info.height,
            alpha,
            data,
        };
        if image.alpha && image.data.chunks_exact(4).all(|pixel| pixel[3] == u8::MAX) {
            image.data = image.rgb_on_white();
            image.alpha = false;
        }
        Ok(image)
    }

    /// RGB pixels, with any transparency composited onto white.
    fn rgb_on_white(&self) -> Vec<u8> {
        if !self.alpha {
            return self.data.clone();
        }
        let blend = |color: u8, alpha: u8| {
            let (color, alpha) = (u32::from(color), u32::from(alpha));
            ((color * alpha + 255 * (255 - alpha) + 127) / 255) as u8
        };
        self.data
            .chunks_exact(4)
            .flat_map(|p| [blend(p[0], p[3]), blend(p[1], p[3]), blend(p[2], p[3])])
            .collect()
    }

    fn check_size(&self, limit: u32) -> Result<(), EncodeError> {
        if self.width > limit || self.height > limit {
            return Err(EncodeError::TooLarge {
                width: self.width,
                height: self.height,
                limit,
            });
        }
        Ok(())
    }

    fn encode_png(&self, compression: PngCompression) -> Result<Vec<u8>, EncodeError> {
        let encode_error = |error: png::EncodingError| EncodeError::Encode(error.to_string());
        let mut output = Vec::new();
        let mut encoder = png::Encoder::new(&mut output, self.width, self.height);
        encoder.set_color(if self.alpha {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        });
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(compression.to_png());
        let mut writer = encoder.write_header().map_err(encode_error)?;
        writer.write_image_data(&self.data).map_err(encode_error)?;
        writer.finish().map_err(encode_error)?;
        Ok(output)
    }

    fn encode_jpeg(&self, quality: u8) -> Result<Vec<u8>, EncodeError> {
        self.check_size(JPEG_MAX_DIMENSION)?;
        let rgb = self.rgb_on_white();
        let mut output = Vec::new();
        jpeg_encoder::Encoder::new(&mut output, quality)
            .encode(
                &rgb,
                self.width as u16,
                self.height as u16,
                jpeg_encoder::ColorType::Rgb,
            )
            .map_err(|error| EncodeError::Encode(error.to_string()))?;
        Ok(output)
    }

    fn encode_webp(&self, quality: Option<u8>) -> Result<Vec<u8>, EncodeError> {
        use libwebp_sys::{WebPEncodeLosslessRGB, WebPEncodeLosslessRGBA, WebPEncodeRGB, WebPEncodeRGBA, WebPFree};

        self.check_size(WEBP_MAX_DIMENSION)?;
        // Within c_int: at most 16383 * 4 bytes per row.
        let (width, height) = (self.width as c_int, self.height as c_int);
        let stride = width * if self.alpha { 4 } else { 3 };
        let pixels = self.data.as_ptr();
        let mut output: *mut u8 = std::ptr::null_mut();
        // SAFETY: `pixels` holds `height` rows of `stride` bytes and outlives the call;
        // libwebp allocates `output`, which is freed below.
        let size = unsafe {
            match (self.alpha, quality) {
                (false, None) => WebPEncodeLosslessRGB(pixels, width, height, stride, &mut output),
                (true, None) => WebPEncodeLosslessRGBA(pixels, width, height, stride, &mut output),
                (false, Some(q)) => WebPEncodeRGB(pixels, width, height, stride, f32::from(q), &mut output),
                (true, Some(q)) => WebPEncodeRGBA(pixels, width, height, stride, f32::from(q), &mut output),
            }
        };
        if output.is_null() {
            return Err(EncodeError::Encode("WebP encoder failed".to_owned()));
        }
        // SAFETY: libwebp wrote `size` bytes to `output`.
        let encoded = unsafe { std::slice::from_raw_parts(output, size) }.to_vec();
        // SAFETY: `output` was allocated by libwebp and is not used afterwards.
        unsafe { WebPFree(output.cast()) };
        if encoded.is_empty() {
            return Err(EncodeError::Encode("WebP encoder failed".to_owned()));
        }
        Ok(encoded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        let mut encoder = png::Encoder::new(&mut output, width, height);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        output
    }

    /// 2x1: an opaque red pixel and a fully transparent one.
    fn transparent_png() -> Vec<u8> {
        png(2, 1, png::ColorType::Rgba, &[255, 0, 0, 255, 0, 0, 0, 0])
    }

    fn gradient(width: u32, height: u32) -> Vec<u8> {
        let data: Vec<u8> = (0..width * height)
            .flat_map(|i| {
                let (x, y) = (i % width, i / width);
                [(x * 7) as u8, (y * 5) as u8, ((x ^ y) * 3) as u8]
            })
            .collect();
        png(width, height, png::ColorType::Rgb, &data)
    }

    fn options() -> EncodeOptions {
        EncodeOptions::default()
    }

    #[test]
    fn picks_encodings_by_extension() {
        let mut options = options();
        assert_eq!(options.encoding_for("png"), None);
        assert_eq!(options.encoding_for("JPG"), Some(Encoding::Jpeg { quality: 90 }));
        assert_eq!(options.encoding_for("jpeg"), Some(Encoding::Jpeg { quality: 90 }));
        assert_eq!(options.encoding_for("webp"), Some(Encoding::Webp { quality: None }));
        assert_eq!(options.encoding_for("bmp"), None);

        options.webp_lossless = false;
        options.webp_quality = 75;
        options.png_compression = Some(PngCompression::High);
        assert_eq!(options.encoding_for("webp"), Some(Encoding::Webp { quality: Some(75) }));
        assert_eq!(options.encoding_for("png"), Some(Encoding::Png(PngCompression::High)));
    }

    #[test]
    fn maps_png_compression_config() {
        assert_eq!(PngCompression::from_config(0), None);
        assert_eq!(PngCompression::from_config(1), Some(PngCompression::Fast));
        assert_eq!(PngCompression::from_config(3), Some(PngCompression::High));
        assert_eq!(PngCompression::from_config(4), None);
        assert_eq!(PngCompression::from_config(-1), None);
        for value in 0..=3 {
            assert_eq!(PngCompression::config_value(PngCompression::from_config(value)), value);
        }
    }

    #[test]
    fn clamps_quality() {
        assert_eq!(clamp_quality(0), 1);
        assert_eq!(clamp_quality(55), 55);
        assert_eq!(clamp_quality(1000), 100);
    }

    #[test]
    fn reads_gray_and_detects_opaque_alpha() {
        let gray = Image::decode_png(&png(1, 1, png::ColorType::GrayscaleAlpha, &[10, 255])).unwrap();
        assert!(!gray.alpha, "fully opaque alpha is dropped");
        assert_eq!(gray.data, [10, 10, 10]);

        let image = Image::decode_png(&transparent_png()).unwrap();
        assert!(image.alpha);
        assert_eq!(image.rgb_on_white(), [255, 0, 0, 255, 255, 255]);
    }

    #[test]
    fn encodes_jpeg_and_quality_changes_size() {
        let source = gradient(64, 64);
        let low = encode(&source, Encoding::Jpeg { quality: 10 }).unwrap();
        let high = encode(&source, Encoding::Jpeg { quality: 100 }).unwrap();
        assert!(low.starts_with(&[0xFF, 0xD8]) && high.starts_with(&[0xFF, 0xD8]));
        assert!(low.len() < high.len());
        // Transparency is flattened instead of failing.
        assert!(encode(&transparent_png(), Encoding::Jpeg { quality: 90 }).is_ok());
    }

    #[test]
    fn encodes_webp() {
        let is_webp = |data: &[u8]| data.starts_with(b"RIFF") && &data[8..12] == b"WEBP";
        let source = gradient(64, 64);
        let lossless = encode(&source, Encoding::Webp { quality: None }).unwrap();
        let low = encode(&source, Encoding::Webp { quality: Some(10) }).unwrap();
        let high = encode(&source, Encoding::Webp { quality: Some(100) }).unwrap();
        assert!(is_webp(&lossless) && is_webp(&low) && is_webp(&high));
        assert!(low.len() < high.len());
        // VP8L is the lossless bitstream, VP8 (or VP8X with alpha) the lossy one.
        assert_eq!(&lossless[12..16], b"VP8L");
        assert_eq!(&low[12..16], b"VP8 ");
        let with_alpha = encode(&transparent_png(), Encoding::Webp { quality: Some(80) }).unwrap();
        assert_eq!(&with_alpha[12..16], b"VP8X");
    }

    #[test]
    fn reencodes_png_losslessly() {
        let source = transparent_png();
        let encoded = encode(&source, Encoding::Png(PngCompression::High)).unwrap();
        assert_eq!(Image::decode_png(&encoded), Image::decode_png(&source));
    }

    #[test]
    fn rejects_oversized_webp_and_invalid_input() {
        let wide = png(WEBP_MAX_DIMENSION + 1, 1, png::ColorType::Grayscale, &vec![0; 16384]);
        assert_eq!(
            encode(&wide, Encoding::Webp { quality: None }),
            Err(EncodeError::TooLarge {
                width: 16384,
                height: 1,
                limit: WEBP_MAX_DIMENSION
            })
        );
        assert!(matches!(
            encode(b"not a png", Encoding::Jpeg { quality: 90 }),
            Err(EncodeError::Decode(_))
        ));
    }
}
