//! HTTP surface for the browser UI. `tiny_http` keeps this to a blocking loop
//! with no async runtime; a morph occupies the server for about a second, which
//! is fine for a single-person demo tool.
//!
//! Every JSON body goes through `api::ok` / `api::fail` — see [`crate::api`].

use std::io::Read;
use std::time::Instant;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::api::{self, codes, Envelope};
use crate::config::{Options, SIZE};
use crate::{image_io, pipeline, samples};

const INDEX: &str = include_str!("../assets/index.html");
const MAX_BODY: u64 = 40 * 1024 * 1024;

pub fn serve(port: u16) -> ! {
	let server = match Server::http(("0.0.0.0", port)) {
		Ok(server) => server,
		Err(error) => {
			eprintln!("cannot bind port {port}: {error}");
			std::process::exit(1);
		}
	};

	println!("Fluxion running");
	println!("  local    http://127.0.0.1:{port}");
	if let Some(ip) = lan_ip() {
		println!("  network  http://{ip}:{port}   (same Wi-Fi, phone works)");
	}
	println!("  ctrl-c to stop");

	for request in server.incoming_requests() {
		if let Err(error) = handle(request) {
			eprintln!("request failed: {error}");
		}
	}
	std::process::exit(0);
}

fn lan_ip() -> Option<std::net::IpAddr> {
	let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
	socket.connect("8.8.8.8:80").ok()?;
	Some(socket.local_addr().ok()?.ip())
}

fn handle(mut request: Request) -> Result<(), String> {
	let method = request.method().clone();
	let url = request.url().split('?').next().unwrap_or("/").to_string();

	match (&method, url.as_str()) {
		(Method::Get, "/") | (Method::Get, "/index.html") => {
			respond(request, 200, "text/html; charset=utf-8", INDEX.as_bytes().to_vec())
		}

		(Method::Get, "/api/samples") => reply(
			request,
			api::ok(json!({
				"size": SIZE,
				"frames": crate::config::NUM_FRAMES,
				"source": samples::names("source"),
				"target": samples::names("target"),
			})),
		),

		(Method::Get, path) if path.starts_with("/api/samples/") => {
			let rest = &path["/api/samples/".len()..];
			match rest.split_once('/') {
				Some((kind, name)) => match samples::find(kind, name) {
					// Image bytes are not a JSON body, so they are not wrapped.
					Some(bytes) => respond(request, 200, "image/jpeg", bytes.to_vec()),
					None => reply(
						request,
						api::fail(
							codes::UNKNOWN_SAMPLE,
							&format!("no sample {kind}/{name}"),
							json!({ "kind": kind, "name": name }),
							404,
						),
					),
				},
				None => reply(
					request,
					api::fail(
						codes::INVALID_REFERENCE,
						"sample path must be <kind>/<name>",
						Value::Null,
						400,
					),
				),
			}
		}

		(Method::Post, "/api/morph") => {
			let mut body = Vec::new();
			if let Err(error) = request.as_reader().take(MAX_BODY + 1).read_to_end(&mut body) {
				return reply(
					request,
					api::fail(codes::BAD_REQUEST_BODY, &error.to_string(), Value::Null, 400),
				);
			}
			if body.len() as u64 > MAX_BODY {
				let megabytes = MAX_BODY / (1024 * 1024);
				return reply(
					request,
					api::fail(
						codes::PAYLOAD_TOO_LARGE,
						&format!(
							"request body over {megabytes} MB; the images were not downscaled before upload"
						),
						json!({ "limitBytes": MAX_BODY, "receivedBytes": body.len() }),
						413,
					),
				);
			}
			handle_morph(request, &body)
		}

		_ => reply(
			request,
			api::fail(codes::NOT_FOUND, "no such route", Value::Null, 404),
		),
	}
}

#[derive(Deserialize)]
struct MorphRequest {
	source: String,
	target: String,
	#[serde(default)]
	frames: Option<usize>,
	#[serde(default)]
	swirl: Option<f32>,
	#[serde(default)]
	repulsion: Option<bool>,
	#[serde(default)]
	grid_smooth: Option<bool>,
	#[serde(default)]
	proximity: Option<f32>,
	#[serde(default)]
	fit: Option<String>,
	#[serde(default)]
	smooth: Option<bool>,
}

fn handle_morph(request: Request, body: &[u8]) -> Result<(), String> {
	let parsed: MorphRequest = match serde_json::from_slice(body) {
		Ok(parsed) => parsed,
		Err(error) => {
			return reply(
				request,
				api::fail(
					codes::BAD_REQUEST_BODY,
					&format!("cannot parse request body: {error}"),
					Value::Null,
					400,
				),
			)
		}
	};

	let defaults = Options::default();
	let options = Options {
		frames: parsed.frames.unwrap_or(defaults.frames),
		swirl: parsed.swirl.unwrap_or(defaults.swirl),
		repulsion: parsed.repulsion.unwrap_or(defaults.repulsion),
		grid_smooth: parsed.grid_smooth.unwrap_or(defaults.grid_smooth),
		proximity: parsed.proximity.unwrap_or(defaults.proximity),
		fit: match parsed.fit.as_deref() {
			Some("stretch") => crate::config::Fit::Stretch,
			_ => defaults.fit,
		},
		render: match parsed.smooth {
			Some(false) => crate::config::RenderMode::Crisp,
			_ => defaults.render,
		},
	};

	let source_bytes = match resolve(&parsed.source) {
		Ok(bytes) => bytes,
		Err(message) => {
			return reply(
				request,
				api::fail(codes::INVALID_REFERENCE, &message, json!({ "field": "source" }), 400),
			)
		}
	};
	let target_bytes = match resolve(&parsed.target) {
		Ok(bytes) => bytes,
		Err(message) => {
			return reply(
				request,
				api::fail(codes::INVALID_REFERENCE, &message, json!({ "field": "target" }), 400),
			)
		}
	};

	let started = Instant::now();
	let outcome = match pipeline::morph(&source_bytes, &target_bytes, options) {
		Ok(outcome) => outcome,
		Err(message) => {
			return reply(
				request,
				api::fail(codes::PIPELINE_FAILED, &message, Value::Null, 422),
			)
		}
	};

	let encode_started = Instant::now();
	let png = image_io::encode_png(&outcome.static_rgb, SIZE);
	let sheet = image_io::encode_sheet(&outcome.frames, SIZE);
	let gif = image_io::encode_gif(&outcome.frames, SIZE, crate::config::FRAME_DELAY_MS);
	let encode_ms = encode_started.elapsed().as_millis();

	let (png, sheet, gif) = match (png, sheet, gif) {
		(Ok(png), Ok(sheet), Ok(gif)) => (png, sheet, gif),
		(a, b, c) => {
			let message = a.err().or(b.err()).or(c.err()).unwrap_or_default();
			return reply(
				request,
				api::fail(codes::ENCODE_FAILED, &message, Value::Null, 500),
			);
		}
	};

	println!(
		"morph {}x{} · assign {} ms · motion {} ms · encode {} ms · total {} ms",
		SIZE,
		SIZE,
		outcome.assign_ms,
		outcome.anim_ms,
		encode_ms,
		started.elapsed().as_millis()
	);

	reply(
		request,
		api::ok(json!({
			"width": SIZE,
			"height": SIZE,
			"frames": outcome.frames.len(),
			"static_png": data_url("image/png", &png),
			"sheet_png": data_url("image/png", &sheet),
			"gif": data_url("image/gif", &gif),
			"assign_ms": outcome.assign_ms,
			"anim_ms": outcome.anim_ms,
			"encode_ms": encode_ms,
		})),
	)
}

/// Accepts `sample:<kind>/<name>`, a `data:` URL, or a raw base64 payload.
fn resolve(reference: &str) -> Result<Vec<u8>, String> {
	if let Some(rest) = reference.strip_prefix("sample:") {
		let (kind, name) = rest
			.split_once('/')
			.ok_or_else(|| format!("bad sample reference: {rest}"))?;
		return samples::find(kind, name)
			.map(|bytes| bytes.to_vec())
			.ok_or_else(|| format!("unknown sample: {rest}"));
	}

	if reference.starts_with("data:") {
		let (_, payload) = reference
			.split_once(";base64,")
			.ok_or_else(|| "image must be base64 encoded".to_string())?;
		return BASE64
			.decode(payload)
			.map_err(|error| format!("bad base64 image: {error}"));
	}

	BASE64
		.decode(reference)
		.map_err(|error| format!("expected sample:... or a data URL ({error})"))
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
	format!("data:{mime};base64,{}", BASE64.encode(bytes))
}

fn header(name: &str, value: &str) -> Header {
	Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("static header")
}

fn respond(request: Request, status: u16, content_type: &str, body: Vec<u8>) -> Result<(), String> {
	let response = Response::from_data(body)
		.with_status_code(StatusCode(status))
		.with_header(header("content-type", content_type))
		.with_header(header("cache-control", "no-store"));
	request.respond(response).map_err(|error| error.to_string())
}

/// Serialises an envelope and sends it with the matching HTTP status.
fn reply(request: Request, envelope: Envelope) -> Result<(), String> {
	let bytes = serde_json::to_vec(&envelope.body).map_err(|error| error.to_string())?;
	respond(request, envelope.status, "application/json", bytes)
}
