//! Decoding, resizing and encoding. Images enter as bytes and leave as bytes;
//! the pipeline only ever sees `[f32; 2]` positions and `[f32; 3]` colours.

use std::io::Cursor;

use image::codecs::gif::GifEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{Delay, ExtendedColorType, Frame, ImageEncoder, RgbaImage};

use crate::config::Fit;

/// One image decomposed into particles: pixel positions in `[0, size-1]` and
/// linear RGB colours in `[0, 1]`. Order is row-major.
pub struct Particles {
	pub positions: Vec<[f32; 2]>,
	pub colors: Vec<[f32; 3]>,
}

impl Particles {
	pub fn len(&self) -> usize {
		self.positions.len()
	}
}

pub fn decode(bytes: &[u8], size: usize, fit: Fit) -> Result<Particles, String> {
	let img = image::load_from_memory(bytes).map_err(|e| format!("cannot decode image: {e}"))?;

	let img = match fit {
		// Cropping keeps proportions; stretching a portrait into a square makes
		// faces visibly wrong, so crop is the default.
		Fit::Crop => {
			let (width, height) = (img.width(), img.height());
			let side = width.min(height);
			img.crop_imm((width - side) / 2, (height - side) / 2, side, side)
		}
		Fit::Stretch => img,
	};
	let img = img.resize_exact(size as u32, size as u32, FilterType::CatmullRom);
	let rgb = img.to_rgb8();

	let mut positions = Vec::with_capacity(size * size);
	let mut colors = Vec::with_capacity(size * size);
	for y in 0..size {
		for x in 0..size {
			let p = rgb.get_pixel(x as u32, y as u32);
			positions.push([y as f32, x as f32]);
			colors.push([
				p[0] as f32 / 255.0,
				p[1] as f32 / 255.0,
				p[2] as f32 / 255.0,
			]);
		}
	}
	Ok(Particles { positions, colors })
}

pub fn to_rgba(rgb: &[f32], size: usize) -> RgbaImage {
	let mut buf = vec![0u8; size * size * 4];
	for (i, px) in rgb.chunks_exact(3).enumerate() {
		buf[i * 4] = to_u8(px[0]);
		buf[i * 4 + 1] = to_u8(px[1]);
		buf[i * 4 + 2] = to_u8(px[2]);
		buf[i * 4 + 3] = 255;
	}
	RgbaImage::from_raw(size as u32, size as u32, buf).expect("buffer sized for the grid")
}

fn to_u8(v: f32) -> u8 {
	(v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn to_rgb8(rgb: &[f32]) -> Vec<u8> {
	rgb.iter().map(|&v| to_u8(v)).collect()
}

pub fn encode_png(rgb: &[f32], size: usize) -> Result<Vec<u8>, String> {
	let data = to_rgb8(rgb);
	let mut out = Vec::new();
	PngEncoder::new(&mut out)
		.write_image(&data, size as u32, size as u32, ExtendedColorType::Rgb8)
		.map_err(|e| format!("png encode failed: {e}"))?;
	Ok(out)
}

/// Frames laid out left-to-right on one wide PNG. The browser slices it with
/// `drawImage`, which keeps full 24-bit colour instead of GIF's 256 colours.
pub fn encode_sheet(frames: &[Vec<f32>], size: usize) -> Result<Vec<u8>, String> {
	let count = frames.len();
	let mut data = vec![0u8; size * size * 3 * count];
	for (f, frame) in frames.iter().enumerate() {
		let rgb = to_rgb8(frame);
		for y in 0..size {
			let src = y * size * 3;
			let dst = (y * size * count + f * size) * 3;
			data[dst..dst + size * 3].copy_from_slice(&rgb[src..src + size * 3]);
		}
	}
	let mut out = Vec::new();
	PngEncoder::new(&mut out)
		.write_image(
			&data,
			(size * count) as u32,
			size as u32,
			ExtendedColorType::Rgb8,
		)
		.map_err(|e| format!("sheet encode failed: {e}"))?;
	Ok(out)
}

pub fn encode_gif(frames: &[Vec<f32>], size: usize, delay_ms: u32) -> Result<Vec<u8>, String> {
	let mut out = Vec::new();
	{
		let mut enc = GifEncoder::new_with_speed(Cursor::new(&mut out), 10);
		enc.set_repeat(image::codecs::gif::Repeat::Infinite)
			.map_err(|e| format!("gif header failed: {e}"))?;
		for frame in frames {
			let img = to_rgba(frame, size);
			enc.encode_frame(Frame::from_parts(
				img,
				0,
				0,
				Delay::from_numer_denom_ms(delay_ms, 1),
			))
			.map_err(|e| format!("gif frame failed: {e}"))?;
		}
	}
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn decode_normalises_and_orders_row_major() {
		let mut img = image::RgbImage::new(2, 2);
		img.put_pixel(0, 0, image::Rgb([255, 0, 0]));
		img.put_pixel(1, 1, image::Rgb([0, 0, 255]));
		let mut bytes = Cursor::new(Vec::new());
		image::DynamicImage::ImageRgb8(img)
			.write_to(&mut bytes, image::ImageFormat::Png)
			.unwrap();

		let p = decode(bytes.get_ref(), 2, Fit::Crop).unwrap();
		assert_eq!(p.len(), 4);
		assert_eq!(p.positions[0], [0.0, 0.0]);
		assert_eq!(p.positions[3], [1.0, 1.0]);
		assert_eq!(p.colors[0], [1.0, 0.0, 0.0]);
		assert_eq!(p.colors[3], [0.0, 0.0, 1.0]);
	}

	#[test]
	fn png_roundtrip_preserves_pixels() {
		let frame: Vec<f32> = (0..12).map(|i| i as f32 / 11.0).collect();
		let png = encode_png(&frame, 2).unwrap();
		let back = image::load_from_memory(&png).unwrap().to_rgb8();
		assert_eq!(back.get_pixel(1, 1)[0], to_u8(frame[9]));
	}

	#[test]
	fn sheet_slices_back_into_frames() {
		let a = vec![1.0f32; 4 * 3];
		let b = vec![0.0f32; 4 * 3];
		let png = encode_sheet(&[a.clone(), b.clone()], 2).unwrap();
		let img = image::load_from_memory(&png).unwrap().to_rgb8();
		assert_eq!(img.width(), 4);
		assert_eq!(img.get_pixel(0, 0)[0], 255);
		assert_eq!(img.get_pixel(3, 0)[0], 0);
	}
}
