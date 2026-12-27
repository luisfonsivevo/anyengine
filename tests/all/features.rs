//! An engine's prefix is the name of its crate, so the crate has to be named after the feature.

pub fn check() {
	let manifest = include_str!("../../Cargo.toml");
	let features = manifest
		.split_once("[features]\n")
		.unwrap()
		.1
		.split_once("\n\n")
		.unwrap()
		.0;
	let names: Vec<&str> = features
		.lines()
		.map(|line| line.split(' ').next().unwrap())
		.collect();
	assert_eq!(
		names,
		crate::ENGINES.iter().map(|(name, _)| *name).collect::<Vec<_>>()
	);
	for (line, name) in features.lines().zip(names) {
		assert_eq!(line, format!("{name} = [\"wasm-bindgen/{name}\"]"));
	}
}
