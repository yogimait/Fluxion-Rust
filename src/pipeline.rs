//! Ties the stages together: decode -> assign -> render -> animate.

use std::time::Instant;

use crate::config::{Options, SIZE};
use crate::image_io;
use crate::{assign, motion, render};

pub struct Outcome {
	/// Assignment render: source colours laid out in the target's shape.
	pub static_rgb: Vec<f32>,
	pub frames: Vec<Vec<f32>>,
	pub assign_ms: u128,
	pub anim_ms: u128,
}

pub fn morph(source_bytes: &[u8], target_bytes: &[u8], opts: Options) -> Result<Outcome, String> {
	let opts = opts.sanitized();
	let source = image_io::decode(source_bytes, SIZE, opts.fit)?;
	let target = image_io::decode(target_bytes, SIZE, opts.fit)?;

	let started = Instant::now();
	let mapping = assign::solve(&source, &target, SIZE, opts.proximity)?;
	let target_positions: Vec<[f32; 2]> = mapping.iter().map(|&j| target.positions[j]).collect();
	let static_rgb = render::scatter(&source.colors, &target_positions, SIZE);
	let assign_ms = started.elapsed().as_millis();

	let started = Instant::now();
	let frames = motion::generate(
		&source.colors,
		&source.positions,
		&target_positions,
		SIZE,
		opts,
	);
	let anim_ms = started.elapsed().as_millis();

	Ok(Outcome {
		static_rgb,
		frames,
		assign_ms,
		anim_ms,
	})
}
