//! Fluxion — image morphing by one-to-one pixel assignment plus particle
//! advection, ported from the Python original and served through a local UI.
//!
//! Run with no arguments for the browser UI, or with `--source` and `--target`
//! for the headless CLI.

mod api;
mod assign;
mod config;
mod image_io;
mod motion;
mod pipeline;
mod render;
mod samples;
mod web;

use std::path::{Path, PathBuf};
use std::time::Instant;

use config::{Options, FRAME_DELAY_MS, SIZE};

const HELP: &str = "\
Fluxion — 100x100 particle morph

USAGE
  fluxion                          start the browser UI on port 8080
  fluxion --port 9000              start the UI on another port
  fluxion --source a.jpg --target b.jpg [options]

OPTIONS
  --source <path>     source image (enables CLI mode)
  --target <path>     target image (enables CLI mode)
  --out <dir>         output directory for CLI mode        [outputs]
  --port <n>          HTTP port for the UI; $PORT is read when absent   [8080]
  --frames <n>        animation frames, 8..240             [60]
  --swirl <f>         swirl strength, 0..0.3               [0.03]
  --proximity <f>     spatial weight, 0.25..4 (higher is subtler) [1.0]
  --no-repulsion      disable short-range particle push
  --no-grid           disable the Gaussian-smoothed flow field
  --stretch           squash the whole image instead of centre-cropping
  --crisp             hard pixel mosaic instead of smooth bilinear shading
  -h, --help          show this help
";

fn main() {
	if let Err(error) = run() {
		eprintln!("error: {error}");
		std::process::exit(1);
	}
}

fn run() -> Result<(), String> {
	let mut source: Option<PathBuf> = None;
	let mut target: Option<PathBuf> = None;
	let mut out_dir = PathBuf::from("outputs");
	// Vercel (and most container hosts) inject the port. `--port` still wins.
	let mut port: u16 = std::env::var("PORT")
		.ok()
		.and_then(|value| value.parse().ok())
		.unwrap_or(8080);
	let mut options = Options::default();

	let mut args = std::env::args().skip(1);
	while let Some(arg) = args.next() {
		let mut value = |name: &str| -> Result<String, String> {
			args.next()
				.ok_or_else(|| format!("{name} needs a value"))
		};
		match arg.as_str() {
			"--source" => source = Some(PathBuf::from(value("--source")?)),
			"--target" => target = Some(PathBuf::from(value("--target")?)),
			"--out" => out_dir = PathBuf::from(value("--out")?),
			"--port" => {
				port = value("--port")?
					.parse()
					.map_err(|_| "--port must be a number".to_string())?
			}
			"--frames" => {
				options.frames = value("--frames")?
					.parse()
					.map_err(|_| "--frames must be a number".to_string())?
			}
			"--swirl" => {
				options.swirl = value("--swirl")?
					.parse()
					.map_err(|_| "--swirl must be a number".to_string())?
			}
			"--proximity" => {
				options.proximity = value("--proximity")?
					.parse()
					.map_err(|_| "--proximity must be a number".to_string())?
			}
			"--no-repulsion" => options.repulsion = false,
			"--no-grid" => options.grid_smooth = false,
			"--stretch" => options.fit = config::Fit::Stretch,
			"--crisp" => options.render = config::RenderMode::Crisp,
			"-h" | "--help" => {
				print!("{HELP}");
				return Ok(());
			}
			other => return Err(format!("unknown argument `{other}` (try --help)")),
		}
	}

	match (source, target) {
		(Some(source), Some(target)) => run_cli(&source, &target, &out_dir, options),
		(None, None) => web::serve(port),
		_ => Err("CLI mode needs both --source and --target".to_string()),
	}
}

fn run_cli(source: &Path, target: &Path, out_dir: &Path, options: Options) -> Result<(), String> {
	let source_bytes = std::fs::read(source).map_err(|e| format!("{}: {e}", source.display()))?;
	let target_bytes = std::fs::read(target).map_err(|e| format!("{}: {e}", target.display()))?;

	println!("Fluxion — {SIZE}x{SIZE} particle morph");
	println!("  source  {}", source.display());
	println!("  target  {}", target.display());

	let started = Instant::now();
	let outcome = pipeline::morph(&source_bytes, &target_bytes, options)?;

	let encode_started = Instant::now();
	let png = image_io::encode_png(&outcome.static_rgb, SIZE)?;
	let gif = image_io::encode_gif(&outcome.frames, SIZE, FRAME_DELAY_MS)?;
	let encode_ms = encode_started.elapsed().as_millis();

	std::fs::create_dir_all(out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
	let png_path = out_dir.join("morph.png");
	let gif_path = out_dir.join("morph.gif");
	std::fs::write(&png_path, png).map_err(|e| format!("{}: {e}", png_path.display()))?;
	std::fs::write(&gif_path, gif).map_err(|e| format!("{}: {e}", gif_path.display()))?;

	println!("  assign  {} ms", outcome.assign_ms);
	println!("  motion  {} ms", outcome.anim_ms);
	println!("  encode  {encode_ms} ms");
	println!("  total   {} ms", started.elapsed().as_millis());
	println!("  wrote   {}", png_path.display());
	println!(
		"  wrote   {} ({} frames @ {} fps)",
		gif_path.display(),
		outcome.frames.len(),
		config::FPS,
	);
	Ok(())
}
