//! The build script of the engines whose crates download prebuilt C++ libraries, but leave them out of
//! what they compile. This puts them into the engine's staticlib.

use std::{env, fs};

fn main() {
	println!("cargo:rerun-if-changed=../include_libraries.rs");
	// Such a crate says where its libraries are, and cargo passes that on as DEP_<name>_LIB.
	let (_, dir) = env::vars()
		.find(|(name, _)| name.starts_with("DEP_") && name.ends_with("_LIB"))
		.expect("the engine's crate says where its libraries are");
	println!("cargo:rustc-link-search=native={dir}");
	for file in fs::read_dir(dir).unwrap() {
		let file = file.unwrap().file_name().into_string().unwrap();
		if let Some(name) = file.strip_prefix("lib").and_then(|file| file.strip_suffix(".a")) {
			println!("cargo:rustc-link-lib=static={name}");
		}
	}
}
