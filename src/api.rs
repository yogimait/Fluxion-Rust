//! Response envelope and error-code registry.
//!
//! Every JSON body this server writes goes through `ok` or `fail`, so the shape
//! cannot drift between endpoints and the `statusCode` in the body always matches
//! the HTTP status. Error codes are registered here, never inlined at a call site.

use serde_json::{json, Map, Value};

pub mod codes {
	pub const BAD_REQUEST_BODY: &str = "BAD_REQUEST_BODY";
	pub const PAYLOAD_TOO_LARGE: &str = "PAYLOAD_TOO_LARGE";
	pub const INVALID_REFERENCE: &str = "INVALID_REFERENCE";
	pub const UNKNOWN_SAMPLE: &str = "UNKNOWN_SAMPLE";
	pub const PIPELINE_FAILED: &str = "PIPELINE_FAILED";
	pub const ENCODE_FAILED: &str = "ENCODE_FAILED";
	pub const NOT_FOUND: &str = "NOT_FOUND";
}

/// A finished response: the HTTP status and the JSON body to send with it.
pub struct Envelope {
	pub status: u16,
	pub body: Value,
}

/// Success with the usual 200.
pub fn ok(data: Value) -> Envelope {
	ok_with(data, 200)
}

/// Success with an explicit status, for callers that need 201 or similar.
pub fn ok_with(data: Value, status: u16) -> Envelope {
	Envelope {
		status,
		body: json!({
			"status": true,
			"statusCode": status,
			"data": data,
		}),
	}
}

/// Failure. `details` is omitted from the body when it is `Value::Null`.
pub fn fail(code: &str, message: &str, details: Value, status: u16) -> Envelope {
	let mut error = Map::new();
	error.insert("code".to_string(), json!(code));
	if !details.is_null() {
		error.insert("details".to_string(), details);
	}
	Envelope {
		status,
		body: json!({
			"status": false,
			"statusCode": status,
			"message": message,
			"error": Value::Object(error),
		}),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn success_envelope_matches_the_http_status() {
		let envelope = ok_with(json!({ "a": 1 }), 201);
		assert_eq!(envelope.status, 201);
		assert_eq!(envelope.body["status"], json!(true));
		assert_eq!(envelope.body["statusCode"], json!(201));
		assert_eq!(envelope.body["data"]["a"], json!(1));
	}

	#[test]
	fn error_envelope_carries_a_code_and_optional_details() {
		let plain = fail(codes::NOT_FOUND, "nothing here", Value::Null, 404);
		assert_eq!(plain.status, 404);
		assert_eq!(plain.body["status"], json!(false));
		assert_eq!(plain.body["statusCode"], json!(404));
		assert_eq!(plain.body["error"]["code"], json!("NOT_FOUND"));
		assert!(plain.body["error"].get("details").is_none());

		let detailed = fail(
			codes::UNKNOWN_SAMPLE,
			"no such sample",
			json!({ "name": "x.jpg" }),
			404,
		);
		assert_eq!(detailed.body["error"]["details"]["name"], json!("x.jpg"));
	}

	#[test]
	fn codes_are_screaming_snake_case_and_unique() {
		let all = [
			codes::BAD_REQUEST_BODY,
			codes::PAYLOAD_TOO_LARGE,
			codes::INVALID_REFERENCE,
			codes::UNKNOWN_SAMPLE,
			codes::PIPELINE_FAILED,
			codes::ENCODE_FAILED,
			codes::NOT_FOUND,
		];
		for code in all {
			assert!(
				code.chars().all(|c| c.is_ascii_uppercase() || c == '_'),
				"{code} must be SCREAMING_SNAKE_CASE"
			);
		}
		let mut sorted = all.to_vec();
		sorted.sort_unstable();
		sorted.dedup();
		assert_eq!(sorted.len(), all.len(), "duplicate error code");
	}
}
