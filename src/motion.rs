//! Particle motion.
//!
//! Per rendered frame the positions are advanced `substeps` times. Each sub-step
//! composes four forces:
//!
//! * attraction toward the assigned target, proportional to remaining distance
//! * a tangential swirl around the image centre that peaks mid-animation
//! * short-range repulsion between particles closer than 2 px
//! * a Gaussian-smoothed velocity field so neighbours move coherently
//!
//! Neighbour lookups use a uniform bucket grid (cell = repulsion radius) instead
//! of a KD-tree. With cell size equal to the query radius, the 3x3 surrounding
//! cells are a superset of every point within the radius, so the result is exact.

use rayon::prelude::*;

use crate::config::{
	Options, ATTRACTION, BLEND_STRENGTH, DAMPING, GRID_SIGMA, LATE_BOOST, REPULSION_RADIUS,
	REPULSION_STRENGTH, VELOCITY_BOOST,
};
use crate::render::draw;

const CELL: f32 = REPULSION_RADIUS;

/// Bucket index over particles, rebuilt whenever positions change materially.
struct BucketGrid {
	dim: usize,
	offset: Vec<u32>,
	order: Vec<u32>,
}

impl BucketGrid {
	fn build(positions: &[[f32; 2]], size: usize) -> Self {
		let dim = (size as f32 / CELL).ceil() as usize + 1;
		let cells = dim * dim;
		let mut offset = vec![0u32; cells + 1];
		let mut bucket_of = vec![0usize; positions.len()];

		for (i, p) in positions.iter().enumerate() {
			let cx = ((p[1] / CELL) as usize).min(dim - 1);
			let cy = ((p[0] / CELL) as usize).min(dim - 1);
			let cell = cy * dim + cx;
			bucket_of[i] = cell;
			offset[cell + 1] += 1;
		}
		for i in 1..=cells {
			offset[i] += offset[i - 1];
		}

		let mut cursor = offset[..cells].to_vec();
		let mut order = vec![0u32; positions.len()];
		for (i, &cell) in bucket_of.iter().enumerate() {
			order[cursor[cell] as usize] = i as u32;
			cursor[cell] += 1;
		}

		Self { dim, offset, order }
	}

	/// Visits every particle in the 3x3 cell neighbourhood around `p`.
	fn for_each_near(&self, p: [f32; 2], mut visit: impl FnMut(usize)) {
		let cx = ((p[1] / CELL) as usize).min(self.dim - 1);
		let cy = ((p[0] / CELL) as usize).min(self.dim - 1);
		let x0 = cx.saturating_sub(1);
		let x1 = (cx + 1).min(self.dim - 1);
		let y0 = cy.saturating_sub(1);
		let y1 = (cy + 1).min(self.dim - 1);

		for y in y0..=y1 {
			for x in x0..=x1 {
				let cell = y * self.dim + x;
				let (from, to) = (self.offset[cell] as usize, self.offset[cell + 1] as usize);
				for k in from..to {
					visit(self.order[k] as usize);
				}
			}
		}
	}
}

pub fn generate(
	colors: &[[f32; 3]],
	source: &[[f32; 2]],
	target: &[[f32; 2]],
	size: usize,
	opts: Options,
) -> Vec<Vec<f32>> {
	let n = source.len();
	let frames_count = opts.frames.max(2);
	let substeps = crate::config::SUBSTEPS;
	let step = 1.0 / (frames_count * substeps) as f32;
	let radius_sq = REPULSION_RADIUS * REPULSION_RADIUS;

	let mut current = source.to_vec();
	let mut previous_velocity = vec![[0f32; 2]; n];

	let mut frames = Vec::with_capacity(frames_count);
	let clock = std::time::Instant::now();
	let mut scatter_ns = 0u128;
	frames.push(draw(colors, &current, size, opts.render));

	for frame in 1..frames_count {
		let t = frame as f32 / (frames_count - 1) as f32;
		let blend = t * t * t * BLEND_STRENGTH;

		for _ in 0..substeps {
			let grid = BucketGrid::build(&current, size);
			let mut velocity = build_velocity(&current, target, size, t, opts, &grid, radius_sq);

			// Momentum: keep 40% of the previous sub-step's velocity.
			for (v, prev) in velocity.iter_mut().zip(&previous_velocity) {
				v[0] = 0.4 * prev[0] + 0.6 * v[0];
				v[1] = 0.4 * prev[1] + 0.6 * v[1];
			}
			std::mem::swap(&mut previous_velocity, &mut velocity);

			for i in 0..n {
				let v = previous_velocity[i];
				current[i][0] = (current[i][0] + step * v[0]).clamp(0.0, (size - 1) as f32);
				current[i][1] = (current[i][1] + step * v[1]).clamp(0.0, (size - 1) as f32);
			}

			// Direct pull, which guarantees convergence instead of a slow asymptote.
			for i in 0..n {
				current[i][0] = (1.0 - blend) * current[i][0] + blend * target[i][0];
				current[i][1] = (1.0 - blend) * current[i][1] + blend * target[i][1];
			}
		}

		let before = std::time::Instant::now();
		frames.push(draw(colors, &current, size, opts.render));
		scatter_ns += before.elapsed().as_nanos();
	}

	if std::env::var_os("FLUXION_TIMING").is_some() {
		let total = clock.elapsed().as_nanos();
		println!(
			"[timing] motion {:.1} ms · scatter {:.1} ms · substeps {:.1} ms",
			total as f64 / 1e6,
			scatter_ns as f64 / 1e6,
			(total - scatter_ns) as f64 / 1e6
		);
	}

	frames
}

fn build_velocity(
	current: &[[f32; 2]],
	target: &[[f32; 2]],
	size: usize,
	t: f32,
	opts: Options,
	grid: &BucketGrid,
	radius_sq: f32,
) -> Vec<[f32; 2]> {
	let n = current.len();
	let center = (size - 1) as f32 * 0.5;
	let late = 1.0 + LATE_BOOST * t * t * t;
	let fade = 1.0 - t;
	let envelope = (std::f32::consts::PI * t).sin();

	// Base attraction, swirl and repulsion are independent per particle.
	let velocity: Vec<[f32; 2]> = (0..n)
		.into_par_iter()
		.map(|i| {
			let p = current[i];

			let mut v = [
				(target[i][0] - p[0]) * ATTRACTION * late,
				(target[i][1] - p[1]) * ATTRACTION * late,
			];

			// Tangential unit vector around the centre, mirrored on the y axis.
			let rel_y = p[0] - center;
			let rel_x = p[1] - center;
			let mut swirl = [-rel_x, rel_y];
			let norm = (swirl[0] * swirl[0] + swirl[1] * swirl[1]).sqrt().max(1e-6);
			swirl[0] /= norm;
			swirl[1] /= norm;
			let swirl_gain = opts.swirl * envelope * fade;
			v[0] += swirl[0] * swirl_gain;
			v[1] += swirl[1] * swirl_gain;

			if opts.repulsion {
				let mut push = [0f32; 2];
				grid.for_each_near(p, |j| {
					if j == i {
						return;
					}
					let dy = p[0] - current[j][0];
					let dx = p[1] - current[j][1];
					let d2 = dy * dy + dx * dx;
					// Coincident particles have no meaningful push direction.
					if d2 > radius_sq || d2 < 1e-12 {
						return;
					}
					let inv = 1.0 / d2.sqrt();
					push[0] += dy * inv * REPULSION_STRENGTH;
					push[1] += dx * inv * REPULSION_STRENGTH;
				});
				v[0] += push[0] * fade;
				v[1] += push[1] * fade;
			}
			v
		})
		.collect();

	// Neighbour average, including the particle itself.
	let mut smoothed: Vec<[f32; 2]> = (0..n)
		.into_par_iter()
		.map(|i| {
			let p = current[i];
			let mut sum = [0f32; 2];
			let mut count = 0f32;
			grid.for_each_near(p, |j| {
				let dy = p[0] - current[j][0];
				let dx = p[1] - current[j][1];
				if dy * dy + dx * dx > radius_sq {
					return;
				}
				sum[0] += velocity[j][0];
				sum[1] += velocity[j][1];
				count += 1.0;
			});
			if count > 0.0 {
				[sum[0] / count, sum[1] / count]
			} else {
				velocity[i]
			}
		})
		.collect();

	if opts.grid_smooth {
		smoothed = smooth_on_grid(&smoothed, current, size);
	}

	for v in &mut smoothed {
		v[0] *= DAMPING * VELOCITY_BOOST;
		v[1] *= DAMPING * VELOCITY_BOOST;
	}
	smoothed
}

/// Scatter velocities onto a dense grid, blur it, then sample back. This is what
/// makes distant particles drift together instead of independently.
fn smooth_on_grid(velocity: &[[f32; 2]], positions: &[[f32; 2]], size: usize) -> Vec<[f32; 2]> {
	let mut grid = vec![[0f32; 2]; size * size];
	let mut counts = vec![0u32; size * size];

	for i in 0..velocity.len() {
		let y = positions[i][0].round().clamp(0.0, (size - 1) as f32) as usize;
		let x = positions[i][1].round().clamp(0.0, (size - 1) as f32) as usize;
		let slot = y * size + x;
		grid[slot][0] += velocity[i][0];
		grid[slot][1] += velocity[i][1];
		counts[slot] += 1;
	}
	for (slot, &count) in counts.iter().enumerate() {
		if count > 0 {
			grid[slot][0] /= count as f32;
			grid[slot][1] /= count as f32;
		}
	}

	let blurred = blur(&grid, size, GRID_SIGMA);

	let mut out = vec![[0f32; 2]; velocity.len()];
	for i in 0..velocity.len() {
		let y = positions[i][0].round().clamp(0.0, (size - 1) as f32) as usize;
		let x = positions[i][1].round().clamp(0.0, (size - 1) as f32) as usize;
		out[i] = blurred[y * size + x];
	}
	out
}

/// Separable Gaussian, clamped at the borders (equivalent to scipy's
/// `mode="nearest"`). Radius is `4 * sigma`, matching scipy's default truncation.
fn blur(src: &[[f32; 2]], size: usize, sigma: f32) -> Vec<[f32; 2]> {
	let radius = (4.0 * sigma + 0.5) as usize;
	let mut weights = vec![0f32; radius * 2 + 1];
	let mut total = 0.0;
	for (k, w) in weights.iter_mut().enumerate() {
		let d = k as f32 - radius as f32;
		*w = (-(d * d) / (2.0 * sigma * sigma)).exp();
		total += *w;
	}
	for w in &mut weights {
		*w /= total;
	}

	let last = size as isize - 1;
	let mut horizontal = vec![[0f32; 2]; size * size];
	for y in 0..size {
		for x in 0..size {
			let mut acc = [0f32; 2];
			for (k, &w) in weights.iter().enumerate() {
				let xx = (x as isize + k as isize - radius as isize).clamp(0, last) as usize;
				let s = src[y * size + xx];
				acc[0] += s[0] * w;
				acc[1] += s[1] * w;
			}
			horizontal[y * size + x] = acc;
		}
	}

	let mut out = vec![[0f32; 2]; size * size];
	for y in 0..size {
		for x in 0..size {
			let mut acc = [0f32; 2];
			for (k, &w) in weights.iter().enumerate() {
				let yy = (y as isize + k as isize - radius as isize).clamp(0, last) as usize;
				let s = horizontal[yy * size + x];
				acc[0] += s[0] * w;
				acc[1] += s[1] * w;
			}
			out[y * size + x] = acc;
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	fn grid_positions(size: usize) -> Vec<[f32; 2]> {
		let mut out = Vec::new();
		for y in 0..size {
			for x in 0..size {
				out.push([y as f32, x as f32]);
			}
		}
		out
	}

	#[test]
	fn neighbours_cover_everything_inside_the_radius() {
		let size = 10;
		let positions = grid_positions(size);
		let grid = BucketGrid::build(&positions, size);
		let p = positions[5 * size + 5];
		let mut found = vec![false; positions.len()];
		grid.for_each_near(p, |j| found[j] = true);

		// The query is a superset: the caller filters by distance, so every point
		// inside the radius must be present even though extra ones are allowed.
		for y in 0..size {
			for x in 0..size {
				let dy = y as f32 - p[0];
				let dx = x as f32 - p[1];
				if dy * dy + dx * dx <= REPULSION_RADIUS * REPULSION_RADIUS {
					assert!(found[y * size + x], "missed ({y}, {x})");
				}
			}
		}
		// Self is returned; the force loop skips it explicitly.
		assert!(found[5 * size + 5]);
	}

	#[test]
	fn blur_keeps_a_constant_field_constant() {
		let size = 8;
		let src = vec![[0.25f32, -0.5f32]; size * size];
		let out = blur(&src, size, 0.5);
		for v in &out {
			assert!((v[0] - 0.25).abs() < 1e-5);
			assert!((v[1] + 0.5).abs() < 1e-5);
		}
	}

	#[test]
	fn animation_converges_toward_the_target() {
		let size = 8;
		let n = size * size;
		let source = grid_positions(size);
		// Target is the same grid rotated by one row: a big, unambiguous displacement.
		let target: Vec<[f32; 2]> = (0..n)
			.map(|i| {
				let src = (i + size) % n;
				source[src]
			})
			.collect();
		let colors: Vec<[f32; 3]> = (0..n)
			.map(|i| [i as f32 / n as f32, 0.5, 0.5])
			.collect();

		let opts = Options {
			frames: 40,
			..Options::default()
		};
		let frames = generate(&colors, &source, &target, size, opts);
		assert_eq!(frames.len(), 40);

		let target_image = draw(&colors, &target, size, opts.render);
		let err = |frame: &[f32]| -> f32 {
			frame
				.iter()
				.zip(&target_image)
				.map(|(a, b)| (a - b).abs())
				.sum::<f32>()
				/ frame.len() as f32
		};

		let first = err(&frames[0]);
		let last = err(frames.last().unwrap());
		assert!(
			last < first * 0.5,
			"final frame should be much closer to the target: first={first:.4} last={last:.4}"
		);
	}
}
