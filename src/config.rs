//! Fixed tunables. Mirrors the original Python `config.py`, with the grid
//! raised from 98 to 100 and the animation constants left untouched so the
//! motion keeps the same feel.

pub const SIZE: usize = 160;

pub const NUM_FRAMES: usize = 60;
pub const FPS: u32 = 10;
pub const FRAME_DELAY_MS: u32 = 1000 / FPS;

/// Sub-steps of advection per rendered frame.
pub const SUBSTEPS: usize = 4;

/// Attraction is proportional to the remaining distance times this factor.
pub const ATTRACTION: f32 = 0.3;
/// Attraction is multiplied by `1 + LATE_BOOST * t^3` so it tightens near the end.
pub const LATE_BOOST: f32 = 1.5;
/// Tangential swirl around the image centre, in pixels per unit step.
pub const SWIRL_STRENGTH: f32 = 0.045;
pub const DAMPING: f32 = 0.85;
pub const VELOCITY_BOOST: f32 = 3.0;

pub const REPULSION_RADIUS: f32 = 2.0;
pub const REPULSION_STRENGTH: f32 = 0.5;
/// Sigma of the Gaussian applied to the scattered velocity grid.
pub const GRID_SIGMA: f32 = 0.5;

/// Direct pull toward the target position, scaled by `t^3 * this`.
pub const BLEND_STRENGTH: f32 = 0.2;

/// How a non-square image is forced into the square grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
	/// Cut a centred square out of the image: keeps proportions, loses edges.
	Crop,
	/// Squash the whole image into the square: keeps everything, distorts.
	Stretch,
}

/// How particle positions become pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderMode {
	/// Bilinear splat: each particle contributes to its four nearest cells. Soft
	/// edges, smooth motion, no collision handling.
	Smooth,
	/// Hard permutation: one cell per particle, collisions pushed to the nearest
	/// free cell. Crisp mosaic.
	Crisp,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
	pub frames: usize,
	pub swirl: f32,
	pub repulsion: bool,
	pub grid_smooth: bool,
	/// Weight of the spatial term against the colour term. Above 1 keeps the
	/// morph closer to the source layout (subtler); below 1 lets colour win.
	pub proximity: f32,
	pub fit: Fit,
	pub render: RenderMode,
}

impl Default for Options {
	fn default() -> Self {
		Self {
			frames: NUM_FRAMES,
			swirl: SWIRL_STRENGTH,
			repulsion: true,
			grid_smooth: true,
			proximity: 1.0,
			fit: Fit::Crop,
			render: RenderMode::Smooth,
		}
	}
}

impl Options {
	/// Clamp caller input so a stray slider cannot allocate or spin forever.
	pub fn sanitized(mut self) -> Self {
		self.frames = self.frames.clamp(8, 240);
		self.swirl = self.swirl.clamp(0.0, 0.3);
		self.proximity = self.proximity.clamp(0.25, 4.0);
		self
	}
}
