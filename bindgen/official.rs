// Included by the build scripts of `wasm_bindgen` and `js_sys`.

use std::path::{Path, PathBuf};
use std::{env, fs, panic};

/// The source folder of the crate that `f` belongs to, where it must panic. A build script isn't
/// otherwise told where cargo keeps the source of its dependencies.
fn source_of(f: impl FnOnce() + panic::UnwindSafe) -> PathBuf {
	static FILE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
	panic::set_hook(Box::new(|info| {
		*FILE.lock().unwrap() = info.location().map(|location| location.file().into());
	}));
	assert!(panic::catch_unwind(f).is_err());
	let _ = panic::take_hook();
	let file = FILE.lock().unwrap().take().expect("a panic has a location");
	let source = file.ancestors().find(|folder| folder.ends_with("src"));
	source.expect("the source is in `src`").to_owned()
}

/// What to change in one file: each text must be in it exactly once.
#[allow(dead_code)]
type Changes = &'static [(&'static str, &'static [(&'static str, &'static str)])];

/// Copies Rust source to `OUT_DIR`, as it would be compiled for 64-bit WebAssembly.
#[allow(dead_code)]
fn copy(from: &Path, to: &Path, name: &str, changes: Changes) {
	fs::create_dir_all(to).unwrap();
	for entry in fs::read_dir(from).unwrap() {
		let path = entry.unwrap().path();
		let file = path.file_name().unwrap().to_str().unwrap();
		let name = if name.is_empty() { file.to_owned() } else { format!("{name}/{file}") };
		if path.is_dir() {
			copy(&path, &to.join(file), &name, changes);
			continue;
		}
		let mut text = fs::read_to_string(&path).unwrap();
		for (_, changes) in changes.iter().filter(|(file, _)| *file == name) {
			for (old, new) in *changes {
				assert_eq!(text.matches(old).count(), 1, "{old:?} in {name}");
				text = text.replace(old, new);
			}
		}
		text = text
			.replace("target_family = \"wasm\"", "all()")
			.replace("target_arch = \"wasm64\"", "all()")
			.replace("target_arch = \"wasm32\"", "any()")
			.replace("#[no_mangle]", "")
			// The other choice requires closures to be `UnwindSafe`.
			.replace("panic = \"unwind\"", "any()");
		if name == "lib.rs" {
			// `include!` doesn't allow these.
			let mut inside = false;
			let outer = |line: &&str| {
				inside |= line.starts_with("#![");
				let keep = !inside && !line.starts_with("//!");
				inside &= !line.ends_with(']');
				keep
			};
			text = text.lines().filter(outer).collect::<Vec<_>>().join("\n");
		}
		fs::write(to.join(file), text).unwrap();
	}
}

fn out_dir() -> PathBuf {
	PathBuf::from(env::var_os("OUT_DIR").unwrap())
}
