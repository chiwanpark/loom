use std::borrow::Cow;
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader};

pub(crate) const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub(crate) const MAX_DIMENSION: u32 = 2000;
pub(crate) const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024 / 4 * 3;
const MIN_DIMENSION: u32 = 200;
const SNIFF_BYTES: u64 = 32;
const JPEG_QUALITY: u8 = 85;

#[derive(Debug)]
pub(crate) struct Prepared {
    pub format: ImageFormat,
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub original_width: u32,
    pub original_height: u32,
}

impl Prepared {
    pub fn mime_type(&self) -> &'static str {
        self.format.to_mime_type()
    }

    pub fn resized(&self) -> bool {
        (self.width, self.height) != (self.original_width, self.original_height)
    }
}

pub(crate) fn sniff(path: &Path) -> std::io::Result<Option<ImageFormat>> {
    let mut head = Vec::new();
    File::open(path)?.take(SNIFF_BYTES).read_to_end(&mut head)?;
    Ok(image::guess_format(&head).ok().filter(|format| {
        matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
        )
    }))
}

pub(crate) fn prepare(data: Vec<u8>, format: ImageFormat) -> image::ImageResult<Prepared> {
    let (width, height) = ImageReader::with_format(Cursor::new(&data), format).into_dimensions()?;
    if width <= MAX_DIMENSION && height <= MAX_DIMENSION && data.len() <= MAX_IMAGE_BYTES {
        return Ok(Prepared {
            format,
            data,
            width,
            height,
            original_width: width,
            original_height: height,
        });
    }
    let image = ImageReader::with_format(Cursor::new(&data), format).decode()?;
    drop(data);
    let mut bound = MAX_DIMENSION;
    loop {
        let resized = if width > bound || height > bound {
            Cow::Owned(image.resize(bound, bound, FilterType::Lanczos3))
        } else {
            Cow::Borrowed(&image)
        };
        let prepared = |format, data| Prepared {
            format,
            data,
            width: resized.width(),
            height: resized.height(),
            original_width: width,
            original_height: height,
        };
        let png = encode_png(&resized)?;
        if png.len() <= MAX_IMAGE_BYTES {
            return Ok(prepared(ImageFormat::Png, png));
        }
        let jpeg = encode_jpeg(&resized)?;
        if jpeg.len() <= MAX_IMAGE_BYTES || bound <= MIN_DIMENSION {
            return Ok(prepared(ImageFormat::Jpeg, jpeg));
        }
        bound = (resized.width().max(resized.height()) * 3 / 4).max(MIN_DIMENSION);
    }
}

fn encode_png(image: &DynamicImage) -> image::ImageResult<Vec<u8>> {
    let mut data = Vec::new();
    image.write_to(&mut Cursor::new(&mut data), ImageFormat::Png)?;
    Ok(data)
}

fn encode_jpeg(image: &DynamicImage) -> image::ImageResult<Vec<u8>> {
    let mut data = Vec::new();
    let rgb = DynamicImage::ImageRgb8(image.to_rgb8());
    rgb.write_with_encoder(JpegEncoder::new_with_quality(&mut data, JPEG_QUALITY))?;
    Ok(data)
}
