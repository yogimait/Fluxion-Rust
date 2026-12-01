//! One-to-one pixel assignment, solved coarse-to-fine over a square ladder.
//!
//! The obvious approach — one exact 25,600 x 25,600 assignment — is a dead end
//! here. It needs a 2.6 GB cost matrix, and on real photographs the cost surface
//! is full of near-ties (lots of pixels share a colour), which makes
//! Jonker-Volgenant's augmenting paths extremely long: measured 156 s at n =
//! 10,000 and 76 s at n = 6,400.
//!
//! So the grid is refined down a ladder of square sizes:
//!
//! 1. assign blocks of `top` pixels (top chosen so there are ~400 of them);
//! 2. for every matched pair, split both squares into four quadrants and assign
//!    those, then recurse;
//! 3. stop at 1x1, which writes the final pixel mapping.
//!
//! Each step is exact for its own sub-problem and composing bijections gives a
//! bijection. Placement granularity reaches a single pixel without ever solving
//! a large problem, which matters visually: a coarse-only solve leaves visible
//! `top`-sized patches in the mosaic.
//!
//! A final local-swap pass trades slots between neighbouring particles, which
//! cleans up the residual seam texture left by the quadrant choices.

use rayon::prelude::*;

use crate::image_io::Particles;

/// Aim for roughly this many top-level blocks. Keeps the first solve small.
const TOP_BLOCKS: usize = 20;
/// Neighbourhood radius, in cells, for the final swap pass.
const SWAP_RADIUS: isize = 3;
const SWEEP_LIMIT: usize = 8;

pub fn solve(
	source: &Particles,
	target: &Particles,
	size: usize,
	proximity: f32,
) -> Result<Vec<usize>, String> {
	let n = size * size;
	if source.len() != n || target.len() != n {
		return Err(format!("expected {n} particles per image"));
	}

	let top = top_side(size);
	let blocks = size / top;
	let stride = size + 1;
	let source_prefix = build_prefix(&source.colors, size);
	let target_prefix = build_prefix(&target.colors, size);

	// Normalisation per ladder level, so position and colour stay balanced as
	// the squares shrink.
	let mut spatial_scale = Vec::new();
	let mut color_scale = Vec::new();
	let mut scale_side = top.max(2);
	while scale_side >= 2 {
		let (spatial, color) = level_scales(&source_prefix, &target_prefix, stride, size, scale_side);
		spatial_scale.push(spatial);
		color_scale.push(color);
		scale_side /= 2;
	}

	// Stage 1: top-level blocks, solved exactly.
	let block_count = blocks * blocks;
	let mut block_cost = vec![0f32; block_count * block_count];
	block_cost
		.par_chunks_mut(block_count)
		.enumerate()
		.for_each(|(a, row)| {
			let (ay, ax) = (a / blocks, a % blocks);
			let source_mean = mean(&source_prefix, stride, ay * top, ax * top, top);
			for (b, cell) in row.iter_mut().enumerate() {
				let (by, bx) = (b / blocks, b % blocks);
				let target_mean = mean(&target_prefix, stride, by * top, bx * top, top);
				let dy = (ay as f32 - by as f32) * top as f32;
				let dx = (ax as f32 - bx as f32) * top as f32;
				*cell = (dy * dy + dx * dx) / spatial_scale[0] * proximity
					+ color_distance(source_mean, target_mean) / color_scale[0];
			}
		});
	let block_mapping = perfect_matching::sapjv::lsap_scalar(&block_cost, block_count, block_count);

	// Stage 2: descend, splitting each matched square into quadrants.
	let mut mapping = vec![usize::MAX; n];
	for (a, &b) in block_mapping.iter().enumerate() {
		descend(
			(a / blocks) * top,
			(a % blocks) * top,
			(b / blocks) * top,
			(b % blocks) * top,
			top,
			1,
			&source_prefix,
			&target_prefix,
			stride,
			size,
			proximity,
			&spatial_scale,
			&color_scale,
			&mut mapping,
		);
	}

	if mapping.iter().any(|&j| j == usize::MAX) {
		return Err("assignment left particles unmatched".to_string());
	}

	// Stage 3: pixel-level polish.
	let spatial = percentile90(n, |i, j| spatial(source, target, i, j));
	let color = percentile90(n, |i, j| color(source, target, i, j));
	refine(&mut mapping, source, target, size, proximity, spatial, color);

	Ok(mapping)
}

/// Largest power of two that divides `size` and leaves at least `TOP_BLOCKS`
/// blocks per side. At 160 this is 4, giving 40 x 40 top blocks.
fn top_side(size: usize) -> usize {
	let mut top = 1;
	while top * 2 < size && size % (top * 2) == 0 && size / (top * 2) >= TOP_BLOCKS.min(size) {
		top *= 2;
	}
	top
}

fn build_prefix(colors: &[[f32; 3]], size: usize) -> Vec<[f32; 3]> {
	let stride = size + 1;
	let mut prefix = vec![[0f32; 3]; stride * stride];
	for y in 0..size {
		for x in 0..size {
			let c = colors[y * size + x];
			let i = (y + 1) * stride + (x + 1);
			let up = y * stride + (x + 1);
			let left = (y + 1) * stride + x;
			let corner = y * stride + x;
			prefix[i][0] = c[0] + prefix[up][0] + prefix[left][0] - prefix[corner][0];
			prefix[i][1] = c[1] + prefix[up][1] + prefix[left][1] - prefix[corner][1];
			prefix[i][2] = c[2] + prefix[up][2] + prefix[left][2] - prefix[corner][2];
		}
	}
	prefix
}

/// Mean colour of the `side` x `side` square at `(y, x)`, in O(1).
fn mean(prefix: &[[f32; 3]], stride: usize, y: usize, x: usize, side: usize) -> [f32; 3] {
	let a = y * stride + x;
	let b = y * stride + x + side;
	let c = (y + side) * stride + x;
	let d = (y + side) * stride + x + side;
	let area = (side * side) as f32;
	[
		(prefix[d][0] - prefix[b][0] - prefix[c][0] + prefix[a][0]) / area,
		(prefix[d][1] - prefix[b][1] - prefix[c][1] + prefix[a][1]) / area,
		(prefix[d][2] - prefix[b][2] - prefix[c][2] + prefix[a][2]) / area,
	]
}

#[inline]
fn color_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
	let r = a[0] - b[0];
	let g = a[1] - b[1];
	let bl = a[2] - b[2];
	r * r + g * g + bl * bl
}

/// Distance between the centres of two quadrants of a square of side `side`.
#[inline]
fn quadrant_distance(a: usize, b: usize, half: isize) -> f32 {
	let dy = ((a / 2) as isize - (b / 2) as isize) * half;
	let dx = ((a % 2) as isize - (b % 2) as isize) * half;
	(dy * dy + dx * dx) as f32
}

/// Estimates the spatial and colour scales for one ladder level by sampling
/// random square pairs and their quadrant costs.
fn level_scales(
	source_prefix: &[[f32; 3]],
	target_prefix: &[[f32; 3]],
	stride: usize,
	size: usize,
	side: usize,
) -> (f32, f32) {
	const SAMPLES: usize = 1 << 15;
	let positions = size / side;
	let half = (side / 2) as isize;

	let mut rng: u64 = 0x2545_F491_4F6C_DD1D;
	let mut pick = || {
		rng ^= rng << 13;
		rng ^= rng >> 7;
		rng ^= rng << 17;
		rng
	};

	let mut spatial = Vec::with_capacity(SAMPLES);
	let mut color = Vec::with_capacity(SAMPLES);
	for _ in 0..SAMPLES {
		let sy = ((pick() % positions as u64) as usize) * side;
		let sx = ((pick() % positions as u64) as usize) * side;
		let ty = ((pick() % positions as u64) as usize) * side;
		let tx = ((pick() % positions as u64) as usize) * side;
		let a = (pick() % 4) as usize;
		let b = (pick() % 4) as usize;

		let quarter = (side / 2) as usize;
		let source_mean = mean(source_prefix, stride, sy + (a / 2) * quarter, sx + (a % 2) * quarter, quarter);
		let target_mean = mean(target_prefix, stride, ty + (b / 2) * quarter, tx + (b % 2) * quarter, quarter);

		spatial.push(quadrant_distance(a, b, half));
		color.push(color_distance(source_mean, target_mean));
	}

	let p90 = |values: &mut Vec<f32>| -> f32 {
		let k = (values.len() as f64 * 0.9) as usize;
		let (_, value, _) = values.select_nth_unstable_by(k, f32::total_cmp);
		(*value).max(1e-6)
	};
	let spatial_scale = p90(&mut spatial);
	let color_scale = p90(&mut color);
	(spatial_scale, color_scale)
}

#[allow(clippy::too_many_arguments)]
fn descend(
	sy: usize,
	sx: usize,
	ty: usize,
	tx: usize,
	side: usize,
	level: usize,
	source_prefix: &[[f32; 3]],
	target_prefix: &[[f32; 3]],
	stride: usize,
	size: usize,
	proximity: f32,
	spatial_scale: &[f32],
	color_scale: &[f32],
	mapping: &mut [usize],
) {
	if side == 1 {
		mapping[sy * size + sx] = ty * size + tx;
		return;
	}

	let half = side / 2;
	let quarter = half;
	let mut source_mean = [[0f32; 3]; 4];
	let mut target_mean = [[0f32; 3]; 4];
	for q in 0..4 {
		let (dy, dx) = ((q / 2) * half, (q % 2) * quarter);
		source_mean[q] = mean(source_prefix, stride, sy + dy, sx + dx, half);
		target_mean[q] = mean(target_prefix, stride, ty + dy, tx + dx, half);
	}

	let spatial = spatial_scale[level.min(spatial_scale.len() - 1)];
	let color = color_scale[level.min(color_scale.len() - 1)];
	let mut cost = [0f32; 16];
	for a in 0..4 {
		for b in 0..4 {
			cost[a * 4 + b] = quadrant_distance(a, b, half as isize) / spatial * proximity
				+ color_distance(source_mean[a], target_mean[b]) / color;
		}
	}
	let choice = perfect_matching::sapjv::lsap_scalar(&cost, 4, 4);

	for q in 0..4 {
		let (dy, dx) = ((q / 2) * half, (q % 2) * half);
		let target_q = choice[q];
		let (tdy, tdx) = ((target_q / 2) * half, (target_q % 2) * half);
		descend(
			sy + dy,
			sx + dx,
			ty + tdy,
			tx + tdx,
			half,
			level + 1,
			source_prefix,
			target_prefix,
			stride,
			size,
			proximity,
			spatial_scale,
			color_scale,
			mapping,
		);
	}
}

/// Local swap refinement: trade slots between particles within `SWAP_RADIUS`
/// cells whenever both end up better off.
fn refine(
	mapping: &mut [usize],
	source: &Particles,
	target: &Particles,
	size: usize,
	proximity: f32,
	spatial_scale: f32,
	color_scale: f32,
) {
	let n = mapping.len();
	let mut owner = vec![0usize; n];
	for (i, &j) in mapping.iter().enumerate() {
		owner[j] = i;
	}

	let cost = |source_index: usize, target_index: usize| -> f32 {
		spatial(source, target, source_index, target_index) / spatial_scale * proximity
			+ color(source, target, source_index, target_index) / color_scale
	};

	for _ in 0..SWEEP_LIMIT {
		let mut swaps = 0usize;
		for i in 0..n {
			let current_target = mapping[i];
			let (ty, tx) = (current_target / size, current_target % size);
			let current_cost = cost(i, current_target);

			let mut best_gain = 0f32;
			let mut best_target = current_target;

			for dy in -SWAP_RADIUS..=SWAP_RADIUS {
				let ny = ty as isize + dy;
				if ny < 0 || ny >= size as isize {
					continue;
				}
				for dx in -SWAP_RADIUS..=SWAP_RADIUS {
					let nx = tx as isize + dx;
					if nx < 0 || nx >= size as isize {
						continue;
					}
					let candidate = ny as usize * size + nx as usize;
					if candidate == current_target {
						continue;
					}
					let other = owner[candidate];
					// Improvement in total cost from exchanging the two slots.
					let gain = current_cost + cost(other, candidate)
						- cost(i, candidate)
						- cost(other, current_target);
					if gain > best_gain {
						best_gain = gain;
						best_target = candidate;
					}
				}
			}

			if best_target != current_target {
				let other = owner[best_target];
				mapping[i] = best_target;
				mapping[other] = current_target;
				owner[best_target] = i;
				owner[current_target] = other;
				swaps += 1;
			}
		}
		if swaps == 0 {
			break;
		}
	}
}

#[inline]
fn spatial(source: &Particles, target: &Particles, i: usize, j: usize) -> f32 {
	let dy = source.positions[i][0] - target.positions[j][0];
	let dx = source.positions[i][1] - target.positions[j][1];
	dy * dy + dx * dx
}

#[inline]
fn color(source: &Particles, target: &Particles, i: usize, j: usize) -> f32 {
	color_distance(source.colors[i], target.colors[j])
}

/// 90th percentile of an `n x n` cost surface, estimated on 2^20 uniform samples.
fn percentile90(n: usize, mut value: impl FnMut(usize, usize) -> f32) -> f32 {
	const SAMPLES: usize = 1 << 20;
	let mut rng: u64 = 0x2545_F491_4F6C_DD1D;
	let mut bucket = Vec::with_capacity(SAMPLES);
	for _ in 0..SAMPLES {
		let mut pick = || {
			rng ^= rng << 13;
			rng ^= rng >> 7;
			rng ^= rng << 17;
			(rng % n as u64) as usize
		};
		let (i, j) = (pick(), pick());
		bucket.push(value(i, j));
	}
	let k = (SAMPLES as f64 * 0.9) as usize;
	let (_, p90, _) = bucket.select_nth_unstable_by(k, f32::total_cmp);
	(*p90).max(1e-6)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn particles(colors: &[[f32; 3]], size: usize) -> Particles {
		let mut positions = Vec::new();
		for y in 0..size {
			for x in 0..size {
				positions.push([y as f32, x as f32]);
			}
		}
		Particles {
			positions,
			colors: colors.to_vec(),
		}
	}

	#[test]
	fn identical_images_map_to_identity() {
		let size = 16;
		let colors: Vec<[f32; 3]> = (0..size * size)
			.map(|i| [(i % 7) as f32 / 7.0, (i % 5) as f32 / 5.0, (i % 3) as f32 / 3.0])
			.collect();
		let a = particles(&colors, size);
		let b = particles(&colors, size);
		let mapping = solve(&a, &b, size, 1.0).unwrap();
		let identity = mapping.iter().enumerate().all(|(i, &j)| i == j);
		assert!(identity, "mapping should be the identity");
	}

	#[test]
	fn mapping_is_a_permutation() {
		let size = 24;
		let a: Vec<[f32; 3]> = (0..size * size)
			.map(|i| [(i % 11) as f32 / 11.0, 0.5, 1.0 - (i % 13) as f32 / 13.0])
			.collect();
		let b: Vec<[f32; 3]> = (0..size * size)
			.map(|i| [1.0 - (i % 17) as f32 / 17.0, (i % 7) as f32 / 7.0, 0.25])
			.collect();
		let mapping = solve(&particles(&a, size), &particles(&b, size), size, 1.0).unwrap();
		assert_eq!(mapping.len(), size * size);
		let mut seen = vec![false; size * size];
		for &j in &mapping {
			assert!(!seen[j], "target {j} assigned twice");
			seen[j] = true;
		}
	}

	/// The ladder must stay close to the globally optimal assignment, otherwise
	/// the coarse levels would be visible as patches in the result.
	#[test]
	fn stays_within_budget_of_the_global_optimum() {
		let size = 48;
		let n = size * size;
		let span = (size - 1) as f32;
		let a: Vec<[f32; 3]> = (0..n)
			.map(|i| {
				let y = (i / size) as f32 / span;
				let x = (i % size) as f32 / span;
				[0.15 + 0.75 * y, 0.45 * x, 0.85 - 0.6 * x]
			})
			.collect();
		let b: Vec<[f32; 3]> = (0..n)
			.map(|i| {
				let y = (i / size) as f32 / span;
				let x = (i % size) as f32 / span;
				[0.85 - 0.55 * x, 0.3 + 0.6 * y, 0.1 + 0.7 * x]
			})
			.collect();
		let source = particles(&a, size);
		let target = particles(&b, size);

		let mapping = solve(&source, &target, size, 1.0).unwrap();

		let sp = percentile90(n, |i, j| spatial(&source, &target, i, j));
		let co = percentile90(n, |i, j| color(&source, &target, i, j));
		let mut full = vec![0f32; n * n];
		for i in 0..n {
			for j in 0..n {
				full[i * n + j] = spatial(&source, &target, i, j) / sp + color(&source, &target, i, j) / co;
			}
		}
		let optimal = perfect_matching::sapjv::lsap_scalar(&full, n, n);

		let total = |assign: &[usize]| -> f32 {
			(0..n)
				.map(|i| spatial(&source, &target, i, assign[i]) / sp + color(&source, &target, i, assign[i]) / co)
				.sum()
		};

		let ours = total(&mapping);
		let best = total(&optimal);
		assert!(
			ours <= best * 1.5,
			"ladder cost {ours:.2} should stay near the optimum {best:.2}"
		);
	}
}