use std::io::Cursor;

use image::imageops::FilterType;
use image::{ImageReader, Limits};

use crate::InferenceError;

pub const MAX_RAW_IMAGE_BYTES: usize = 6 * 1024 * 1024;
pub const MAX_IMAGE_DIMENSION: u32 = 4096;
pub const MAX_DECODE_ALLOC_BYTES: u64 = 32 * 1024 * 1024;

// Standard ImageNet / DINOv3-ConvNeXt channel normalization constants
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// Decodes raw PNG or JPEG bytes with strict decompression-bomb resource limits,
/// resizes to `(image_size, image_size)`, and returns a normalized CHW `f32` tensor.
pub fn decode_rgb_nchw(raw_bytes: &[u8], image_size: usize) -> Result<Vec<f32>, InferenceError> {
    if raw_bytes.is_empty() {
        return Err(InferenceError::InvalidImage(
            "empty image payload".to_owned(),
        ));
    }
    if raw_bytes.len() > MAX_RAW_IMAGE_BYTES {
        return Err(InferenceError::InvalidImage(format!(
            "encoded image exceeds {MAX_RAW_IMAGE_BYTES} bytes"
        )));
    }
    let dim_u32 = u32::try_from(image_size)
        .map_err(|_| InferenceError::InvalidImage("invalid target image_size".to_owned()))?;
    if dim_u32 == 0 || dim_u32 > MAX_IMAGE_DIMENSION {
        return Err(InferenceError::InvalidImage(format!(
            "unsupported target image_size {image_size}"
        )));
    }

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);

    let mut reader = ImageReader::new(Cursor::new(raw_bytes))
        .with_guessed_format()
        .map_err(|e| InferenceError::InvalidImage(format!("format probe failed: {e}")))?;
    if reader.format().is_none() {
        return Err(InferenceError::InvalidImage(
            "unrecognized image format (expected PNG or JPEG)".to_owned(),
        ));
    }
    reader.limits(limits);

    let decoded = reader
        .decode()
        .map_err(|e| InferenceError::InvalidImage(format!("image decode failed: {e}")))?;
    let resized = decoded
        .resize_exact(dim_u32, dim_u32, FilterType::Triangle)
        .to_rgb8();

    let plane = image_size.saturating_mul(image_size);
    let mut out = vec![0.0_f32; 3_usize.saturating_mul(plane)];
    for (idx, pixel) in resized.pixels().enumerate() {
        let r = (f32::from(pixel[0]) / 255.0 - MEAN[0]) / STD[0];
        let g = (f32::from(pixel[1]) / 255.0 - MEAN[1]) / STD[1];
        let b = (f32::from(pixel[2]) / 255.0 - MEAN[2]) / STD[2];
        if let Some(slot) = out.get_mut(idx) {
            *slot = r;
        }
        if let Some(slot) = out.get_mut(plane.saturating_add(idx)) {
            *slot = g;
        }
        if let Some(slot) = out.get_mut(plane.saturating_mul(2).saturating_add(idx)) {
            *slot = b;
        }
    }
    Ok(out)
}
