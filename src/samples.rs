//! Demo images embedded in the binary so the app is one self-contained file.

pub struct Sample {
	pub kind: &'static str,
	pub name: &'static str,
	pub bytes: &'static [u8],
}

const fn s(kind: &'static str, name: &'static str, bytes: &'static [u8]) -> Sample {
	Sample { kind, name, bytes }
}

pub static SAMPLES: &[Sample] = &[
	s("source", "batman.jpg", include_bytes!("../assets/samples/source/batman.jpg")),
	s("source", "batman2.jpg", include_bytes!("../assets/samples/source/batman2.jpg")),
	s("source", "sample.jpg", include_bytes!("../assets/samples/source/sample.jpg")),
	s("source", "sample2.jpg", include_bytes!("../assets/samples/source/sample2.jpg")),
	s("target", "obama.jpg", include_bytes!("../assets/samples/target/obama.jpg")),
	s("target", "joker.jpg", include_bytes!("../assets/samples/target/joker.jpg")),
];

pub fn find(kind: &str, name: &str) -> Option<&'static [u8]> {
	SAMPLES
		.iter()
		.find(|sample| sample.kind == kind && sample.name == name)
		.map(|sample| sample.bytes)
}

pub fn names(kind: &str) -> Vec<&'static str> {
	SAMPLES
		.iter()
		.filter(|sample| sample.kind == kind)
		.map(|sample| sample.name)
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_embedded_sample_decodes_at_grid_size() {
		for sample in SAMPLES {
			let particles = crate::image_io::decode(sample.bytes, 8, crate::config::Fit::Crop).unwrap();
			assert_eq!(particles.len(), 64, "{} / {}", sample.kind, sample.name);
		}
	}
}
