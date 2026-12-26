//! Tells rustc where `prefixed_engine!` puts the engines.

fn main() {
	println!("cargo:rerun-if-changed=build.rs");
	println!(
		"cargo:rustc-link-search=native={}",
		std::env::var("OUT_DIR").unwrap()
	);
}
