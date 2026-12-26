fn main() {
	if std::env::var("CARGO_CFG_TARGET_POINTER_WIDTH").as_deref() != Ok("64") {
		panic!("quickjs_bellard_embedded supports 64-bit targets only; use quickjs_ng_embedded instead");
	}
	println!("cargo:rerun-if-changed=quickjs");
	println!("cargo:rerun-if-changed=anyengine.c");
	if !std::path::Path::new("quickjs/quickjs.c").exists() {
		panic!("QuickJS's source is missing. Fetch it with: git submodule update --init");
	}
	let version = std::fs::read_to_string("quickjs/VERSION").unwrap();
	cc::Build::new()
		.files(["quickjs", "libregexp", "libunicode", "cutils", "dtoa"].map(|f| format!("quickjs/{f}.c")))
		.file("anyengine.c")
		.include("quickjs")
		.define("_GNU_SOURCE", None)
		.define("CONFIG_VERSION", format!("\"{}\"", version.trim()).as_str())
		.flag("-fwrapv")
		.opt_level(2) // an unoptimised interpreter is unusably slow, even in debug builds
		.warnings(false)
		.compile("anyengine_quickjs");
}
