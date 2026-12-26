//! Puts the C++ libraries that libjs-sys downloads into this crate's staticlib.

use std::{env, fs, path::Path};

fn main() {
	println!("cargo:rerun-if-changed=build.rs");
	let dir = env::var("DEP_LIBJS_LIB").expect("libjs-sys says where its libraries are");
	println!("cargo:rustc-link-search=native={dir}");
	for file in fs::read_dir(Path::new(&dir)).unwrap() {
		let file = file.unwrap().file_name().into_string().unwrap();
		if let Some(name) = file.strip_prefix("lib").and_then(|file| file.strip_suffix(".a")) {
			println!("cargo:rustc-link-lib=static={name}");
		}
	}
}
