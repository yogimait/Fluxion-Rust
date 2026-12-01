//! Rendering particles back to a grid.
//!
//! Every particle writes its exact colour into its rounded slot. When two
//! particles round to the same slot, the ones that arrived first keep it and the
//! others are placed into the nearest slot that is still free. Because the count
//! of particles equals the count of slots, the grid fills exactly.
//!
//! Placement is the hot path of the whole animation, so collisions are resolved
//! in two passes:
//!
//! 1. every particle claims its preferred cell if still free, otherwise it is
//!    queued as spilled;
//! 2. the free cells are indexed by a uniform bucket grid, and each spilled
//!    particle takes the nearest one, removing it from its bucket.
//!
//! Resolving one-by-one with an expanding search is `O(k^2)` in the number of
//! collided particles, which is where the animation time went at larger grids
//! (measured: 1.0 s of a 1.8 s motion stage at 160x160). The bucket index makes
//! each placement effectively constant.

use crate::config::RenderMode;

/// Pixels per bucket side for the free-cell index.
const BUCKET: usize = 4;

/// `colors[i]` is drawn at `positions[i]`. Returns `size * size * 3` floats.
pub fn draw(colors: &[[f32; 3]], positions: &[[f32; 2]], size: usize, mode: RenderMode) -> Vec<f32> {
	match mode {
		RenderMode::Smooth => splat(colors, positions, size),
		RenderMode::Crisp => scatter(colors, positions, size),
	}
}

/// Bilinear splat with per-cell weight normalisation.
///
/// A particle sitting on a cell centre lands entirely in that cell, so a still
/// frame of integral positions is reproduced exactly. Sub-cell offsets bleed a
/// fraction into the neighbours, which is what removes the hard pixel edges.
pub fn splat(colors: &[[f32; 3]], positions: &[[f32; 2]], size: usize) -> Vec<f32> {
	let n = size * size;
	let mut accum = vec![0f32; n * 3];
	let mut weight = vec![0f32; n];
	let limit = (size - 1) as f32;

	for i in 0..colors.len() {
		let y = positions[i][0].clamp(0.0, limit);
		let x = positions[i][1].clamp(0.0, limit);
		let y0 = y.floor() as usize;
		let x0 = x.floor() as usize;
		let y1 = (y0 + 1).min(size - 1);
		let x1 = (x0 + 1).min(size - 1);
		let fy = y - y0 as f32;
		let fx = x - x0 as f32;

		let taps = [
			(y0, x0, (1.0 - fy) * (1.0 - fx)),
			(y0, x1, (1.0 - fy) * fx),
			(y1, x0, fy * (1.0 - fx)),
			(y1, x1, fy * fx),
		];

		for (yy, xx, tap_weight) in taps {
			if tap_weight <= 0.0 {
				continue;
			}
			let cell = yy * size + xx;
			accum[cell * 3] += colors[i][0] * tap_weight;
			accum[cell * 3 + 1] += colors[i][1] * tap_weight;
			accum[cell * 3 + 2] += colors[i][2] * tap_weight;
			weight[cell] += tap_weight;
		}
	}

	for cell in 0..n {
		if weight[cell] > 1e-6 {
			let inverse = 1.0 / weight[cell];
			accum[cell * 3] *= inverse;
			accum[cell * 3 + 1] *= inverse;
			accum[cell * 3 + 2] *= inverse;
		}
	}
	accum
}

/// Hard permutation: one cell per particle, collisions placed nearby.
pub fn scatter(colors: &[[f32; 3]], positions: &[[f32; 2]], size: usize) -> Vec<f32> {
	let n = size * size;
	let mut out = vec![0f32; n * 3];
	let mut occupied = vec![false; n];
	let mut spilled: Vec<u32> = Vec::new();

	let limit = (size - 1) as f32;

	// Pass 1: preferred cells.
	for i in 0..colors.len() {
		let py = positions[i][0].round().clamp(0.0, limit) as usize;
		let px = positions[i][1].round().clamp(0.0, limit) as usize;
		let cell = py * size + px;
		if occupied[cell] {
			spilled.push(i as u32);
			continue;
		}
		occupied[cell] = true;
		let base = cell * 3;
		out[base] = colors[i][0];
		out[base + 1] = colors[i][1];
		out[base + 2] = colors[i][2];
	}

	if spilled.is_empty() {
		return out;
	}

	// Pass 2: index whatever is left and place the spilled particles.
	let free: Vec<u32> = (0..n as u32).filter(|&cell| !occupied[cell as usize]).collect();
	let mut buckets = FreeBuckets::build(&free, size);

	for particle in spilled {
		let index = particle as usize;
		let py = positions[index][0].round().clamp(0.0, limit) as usize;
		let px = positions[index][1].round().clamp(0.0, limit) as usize;
		let cell = match buckets.take_nearest(size, py, px) {
			Some(cell) => cell,
			None => continue,
		};
		let base = cell * 3;
		out[base] = colors[index][0];
		out[base + 1] = colors[index][1];
		out[base + 2] = colors[index][2];
	}
	out
}

/// Uniform bucket grid over the still-free cells.
struct FreeBuckets {
	bucket: usize,
	cols: usize,
	cells: Vec<Vec<u32>>,
}

impl FreeBuckets {
	fn build(free: &[u32], size: usize) -> Self {
		let cols = size.div_ceil(BUCKET);
		let mut cells = vec![Vec::new(); cols * cols];
		for &cell in free {
			let cell = cell as usize;
			let y = cell / size;
			let x = cell % size;
			cells[(y / BUCKET) * cols + (x / BUCKET)].push(cell as u32);
		}
		Self {
			bucket: BUCKET,
			cols,
			cells,
		}
	}

	/// Removes and returns the free cell nearest to `(py, px)`.
	fn take_nearest(&mut self, size: usize, py: usize, px: usize) -> Option<usize> {
		let by = (py / self.bucket) as isize;
		let bx = (px / self.bucket) as isize;
		let cols = self.cols as isize;

		let mut best = usize::MAX;
		let mut best_dist = u32::MAX;
		let mut first_hit = -1isize;

		for ring in 0..=cols {
			let hit = self.scan_ring(ring, by, bx, cols, size, py, px, &mut best, &mut best_dist);
			if hit {
				if first_hit < 0 {
					first_hit = ring;
				}
				// One extra ring: a diagonal bucket can still hold a nearer cell
				// than the best one found at the first hit.
				if ring >= first_hit + 1 {
					break;
				}
			}
		}

		if best == usize::MAX {
			return None;
		}

		let bucket = ((best / size) / BUCKET) * self.cols + ((best % size) / BUCKET);
		if let Some(position) = self.cells[bucket].iter().position(|&cell| cell as usize == best) {
			self.cells[bucket].swap_remove(position);
		}
		Some(best)
	}

	/// Visits only the perimeter buckets of `ring`, so a long search stays
	/// `O(r^2)` instead of the `O(r^3)` of scanning each square in full.
	#[allow(clippy::too_many_arguments)]
	fn scan_ring(
		&self,
		ring: isize,
		by: isize,
		bx: isize,
		cols: isize,
		size: usize,
		py: usize,
		px: usize,
		best: &mut usize,
		best_dist: &mut u32,
	) -> bool {
		let mut hit = false;
		if ring == 0 {
			self.scan_bucket(by, bx, cols, size, py, px, best, best_dist, &mut hit);
			return hit;
		}
		for d in -ring..=ring {
			self.scan_bucket(by - ring, bx + d, cols, size, py, px, best, best_dist, &mut hit);
			self.scan_bucket(by + ring, bx + d, cols, size, py, px, best, best_dist, &mut hit);
		}
		for d in (-ring + 1)..ring {
			self.scan_bucket(by + d, bx - ring, cols, size, py, px, best, best_dist, &mut hit);
			self.scan_bucket(by + d, bx + ring, cols, size, py, px, best, best_dist, &mut hit);
		}
		hit
	}

	#[allow(clippy::too_many_arguments)]
	fn scan_bucket(
		&self,
		by: isize,
		bx: isize,
		cols: isize,
		size: usize,
		py: usize,
		px: usize,
		best: &mut usize,
		best_dist: &mut u32,
		hit: &mut bool,
	) {
		if by < 0 || bx < 0 || by >= cols || bx >= cols {
			return;
		}
		for &cell in &self.cells[(by * cols + bx) as usize] {
			*hit = true;
			let cell = cell as usize;
			let dy = (cell / size).abs_diff(py) as u32;
			let dx = (cell % size).abs_diff(px) as u32;
			let dist = dy * dy + dx * dx;
			if dist < *best_dist {
				*best_dist = dist;
				*best = cell;
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn permutation_reproduces_pixels_exactly() {
		let size = 4;
		let mut colors = Vec::new();
		for i in 0..size * size {
			colors.push([i as f32 / 32.0, 0.5, 1.0 - i as f32 / 32.0]);
		}
		// Rotate the whole grid by one slot: every particle is displaced.
		let mut mapping: Vec<usize> = (1..size * size).collect();
		mapping.push(0);
		let mut positions = Vec::new();
		for &src in &mapping {
			positions.push([(src / size) as f32, (src % size) as f32]);
		}

		let out = scatter(&colors, &positions, size);
		for (i, &slot) in mapping.iter().enumerate() {
			let dst = slot * 3;
			assert!((out[dst] - colors[i][0]).abs() < 1e-6);
			assert!((out[dst + 1] - colors[i][1]).abs() < 1e-6);
		}
	}

	#[test]
	fn collision_takes_the_adjacent_slot() {
		let size = 3;
		let colors = vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
		let positions = vec![[1.0, 1.0], [1.0, 1.0]];
		let out = scatter(&colors, &positions, size);
		let pixel = |y: usize, x: usize| {
			let b = (y * size + x) * 3;
			[out[b], out[b + 1], out[b + 2]]
		};
		assert_eq!(pixel(1, 1), [1.0, 0.0, 0.0]);
		// Nearest free slot to (1,1) is an orthogonal neighbour.
		let neighbours = [pixel(0, 1), pixel(2, 1), pixel(1, 0), pixel(1, 2)];
		assert!(
			neighbours.contains(&[0.0, 1.0, 0.0]),
			"second particle must land next to the first"
		);
	}

	/// Every cell must be written exactly once when the particle count matches
	/// the grid; a bookkeeping slip would leave black holes.
	#[test]
	fn every_cell_is_filled_even_with_heavy_collisions() {
		let size = 12;
		let n = size * size;
		let colors = vec![[1.0f32, 1.0, 1.0]; n];
		let mut positions = Vec::with_capacity(n);
		for i in 0..n {
			// Squash everything into a small corner so collisions cascade.
			positions.push([(i % 3) as f32, (i % 5) as f32]);
		}
		let out = scatter(&colors, &positions, size);
		for cell in 0..n {
			assert_eq!(out[cell * 3], 1.0, "cell {cell} was never written");
		}
	}

	/// The bucket index must return the true nearest free cell, otherwise the
	/// picture would depend on bucket boundaries.
	#[test]
	fn bucket_search_finds_the_true_nearest() {
		let size = 20;
		let free: Vec<u32> = [0u32, 7, 20 * 5 + 6, 20 * 17 + 18, 20 * 19 + 1]
			.iter()
			.copied()
			.collect();
		let mut buckets = FreeBuckets::build(&free, size);

		let (py, px) = (16, 4);
		let brute = |py: usize, px: usize, cells: &[u32]| -> usize {
			cells
				.iter()
				.map(|&c| c as usize)
				.min_by_key(|&c| {
					let dy = (c / size).abs_diff(py);
					let dx = (c % size).abs_diff(px);
					dy * dy + dx * dx
				})
				.unwrap()
		};
		let expected = brute(py, px, &free);
		assert_eq!(buckets.take_nearest(size, py, px), Some(expected));

		// The taken cell must be gone on the next query.
		let remaining: Vec<u32> = free.iter().copied().filter(|&c| c as usize != expected).collect();
		assert_eq!(buckets.take_nearest(size, py, px), Some(brute(py, px, &remaining)));
	}
}