//! Engines contain different versions of the same libraries under the same names. The linker would
//! let one engine use another's, or refuse to link them. So every engine goes through this, which puts
//! the name of its feature flag before every name in it. Afterwards an engine can only refer to its own
//! code, Rust's standard library, and the system's C and C++ libraries, or the build fails.
//!
//! This is a macro rather than a build script because it has to run after cargo has compiled the
//! engine's Rust code, and a build script may run before that.

use proc_macro::TokenStream;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// Links the engine whose feature flag this is given.
#[proc_macro]
pub fn prefixed_engine(flag: TokenStream) -> TokenStream {
	let flag = &flag.to_string();
	let declarations = format!(
		r#"unsafe extern "Rust" {{
            #[link_name = "{flag}_engine_start"]
            pub safe fn start(prelude: &str, print: anyengine_backend::Print) -> Box<dyn anyengine_backend::Backend>;
        }}"#
	);
	// rustc ignores `link` on a block that is `extern "Rust"`, so the links need one of another kind.
	format!("{} unsafe extern \"C\" {{}} {declarations}", prefix(flag))
		.parse()
		.unwrap()
}

/// Writes a prefixed copy of the engine to OUT_DIR, and returns the attributes that link it.
fn prefix(flag: &str) -> String {
	let args: Vec<String> = env::args().collect();
	if !args
		.iter()
		.any(|arg| arg.starts_with("--emit") && arg.contains("link"))
	{
		return String::new(); // `cargo check` compiles no libraries and needs none
	}
	if env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os != "linux") || !cfg!(target_os = "linux") {
		panic!("anyengine can currently be built only on and for Linux");
	}
	let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
	let prefix = format!("{flag}_");
	// cargo may compile the same crate for several combinations of features, all with this OUT_DIR. It
	// gives each a number, which keeps their files apart.
	let number = args
		.iter()
		.find_map(|arg| arg.strip_prefix("extra-filename="))
		.expect("cargo gives a number");
	let file = |state: &str| out.join(format!("lib{flag}{number}{state}.a"));
	let engine = file(".original");
	let std = standard_library(&args);
	copy_without_std(&find(flag, &args), &engine, &std);

	// The C++ runtime is a shared library that the system provides. (V8 contains one of its own instead.)
	let system = system_names(&std);
	let missing = |shared: &[PathBuf]| -> HashSet<String> {
		let mut provided = own_names(&[&engine]);
		provided.extend(names_with(shared, &["-D", "--defined-only"]));
		let needed = names(&[&engine], "-u").into_iter();
		needed
			.filter(|name| !provided.contains(name) && !from_system(name, &system))
			.collect()
	};
	let shared = [("stdc++", "libstdc++.so.6"), ("atomic", "libatomic.so.1")]
		.map(|(name, file)| (name, compiler_file(file)));
	let unknown = missing(&shared.clone().map(|(_, path)| path));
	assert!(
		unknown.is_empty(),
		"{flag} uses names from outside itself, std and the system: {unknown:?}"
	);
	let needed = missing(&[]);
	let system_libraries = shared
		.iter()
		.filter(|(_, path)| !needed.is_disjoint(&names_with(&[path], &["-D", "--defined-only"])));

	let list = out.join(format!("names{number}"));
	let own = own_names(&[&engine]);
	fs::write(
		&list,
		own.iter()
			.map(|name| format!("{name} {prefix}{name}\n"))
			.collect::<String>(),
	)
	.unwrap();
	let copy = file(".unchecked");
	run(Command::new("objcopy")
		.arg("--redefine-syms")
		.args([&list, &engine, &copy]));
	let unprefixed: Vec<String> = own_names(&[&copy])
		.into_iter()
		.filter(|name| !name.starts_with(&prefix))
		.collect();
	assert!(
		unprefixed.is_empty(),
		"{flag} has names without its prefix: {unprefixed:?}"
	);
	// Only a library that has passed gets the name it is linked by.
	fs::rename(copy, file("")).unwrap();
	fs::remove_file(&engine).unwrap();
	fs::remove_file(list).unwrap();
	let mut links = format!("#[link(name = \"{flag}{number}\", kind = \"static\", modifiers = \"-bundle\")]");
	for (name, _) in system_libraries {
		links += &format!("#[link(name = \"{name}\", kind = \"dylib\")]");
	}
	links
}

/// The engine as cargo compiled it. cargo tells rustc where its Rust library is, and this is next to it.
fn find(flag: &str, args: &[String]) -> PathBuf {
	let start = format!("{flag}=");
	let path = args
		.iter()
		.find_map(|arg| arg.strip_prefix(&start))
		.expect("the engine is a dependency");
	let path = Path::new(path).with_extension("a");
	assert!(path.exists(), "cargo has not compiled {path:?}");
	path
}

/// The libraries of Rust's standard library, which the program already contains.
fn standard_library(args: &[String]) -> Vec<PathBuf> {
	let sysroot = run(Command::new(&args[0]).args(["--print", "sysroot"]));
	let rustlib = Path::new(sysroot.trim()).join("lib/rustlib");
	let target = args
		.iter()
		.position(|arg| arg == "--target")
		.map(|at| args[at + 1].clone());
	let target = target.unwrap_or_else(|| {
		let version = run(Command::new(&args[0]).arg("-vV"));
		version
			.lines()
			.find_map(|line| line.strip_prefix("host: "))
			.unwrap()
			.to_string()
	});
	let files = fs::read_dir(rustlib.join(target).join("lib"))
		.unwrap()
		.map(|file| file.unwrap().path());
	files
		.filter(|path| path.extension().is_some_and(|extension| extension == "rlib"))
		.collect()
}

fn copy_without_std(library: &Path, copy: &Path, std: &[PathBuf]) {
	let members = |library: &Path| run(Command::new("ar").arg("t").arg(library));
	let std: String = std.iter().map(|library| members(library)).collect();
	let mut remove: HashSet<&str> = std.lines().collect();
	// So does the object in which rustc connects Rust's allocator, whose names all contain `__rustc`.
	let symbols = run(Command::new("nm")
		.args(["-g", "-A", "--defined-only", "--format=posix"])
		.arg(library));
	let (mut allocator, mut other) = (HashSet::new(), HashSet::new());
	for line in symbols.lines() {
		// library.a[member.o]: name type value size
		if let Some((file, rest)) = line.split_once("]: ") {
			let member = file.rsplit_once('[').unwrap().1;
			if rest.contains("__rustc") {
				allocator.insert(member)
			} else {
				other.insert(member)
			};
		}
	}
	remove.extend(allocator.difference(&other));
	fs::copy(library, copy).unwrap();
	let all = members(library);
	run(Command::new("ar")
		.arg("d")
		.arg(copy)
		.args(all.lines().filter(|name| remove.contains(name))));
}

/// Every name that comes from Rust's standard library, the C library, the compiler or the linker.
fn system_names(std: &[PathBuf]) -> HashSet<String> {
	let mut system = names(std, "--defined-only");
	system.extend(names(&[compiler_file("libgcc.a")], "--defined-only"));
	for file in [
		"libc.so.6",
		"libm.so.6",
		"libgcc_s.so.1",
		"ld-linux-x86-64.so.2",
		"ld-linux-aarch64.so.1",
	] {
		let path = compiler_file(file);
		if path.exists() {
			system.extend(names_with(&[&path], &["-D", "--defined-only"]));
		}
	}
	system.extend(["_GLOBAL_OFFSET_TABLE_", "__dso_handle", "__ehdr_start", "atexit"].map(String::from));
	system
}

/// Every name in the libraries that the linker could match with one elsewhere: what they define, and what
/// their section groups are called. The linker keeps only one group of each name.
fn own_names(libraries: &[&PathBuf]) -> HashSet<String> {
	let mut own = names(libraries, "--defined-only");
	let groups = run(Command::new("readelf")
		.args(["--section-groups", "--wide"])
		.args(libraries));
	for line in groups.lines().filter(|line| line.contains("group section [")) {
		// COMDAT group section [    1] `.group' [name] contains 2 sections:
		let name = line
			.split_once("' [")
			.and_then(|(_, rest)| rest.split_once("] contains"));
		own.insert(
			name.unwrap_or_else(|| panic!("cannot read {line:?}"))
				.0
				.to_string(),
		);
	}
	own
}

fn from_system(name: &str, system: &HashSet<String>) -> bool {
	let from_linker = ["__start_", "__stop_"]
		.iter()
		.any(|start| name.starts_with(start));
	system.contains(name) || name.contains("__rustc") || from_linker
}

fn names(libraries: &[impl AsRef<Path>], kind: &str) -> HashSet<String> {
	names_with(libraries, &["-g", kind])
}

fn names_with(libraries: &[impl AsRef<Path>], options: &[&str]) -> HashSet<String> {
	if libraries.is_empty() {
		return HashSet::new(); // nm would look for a.out
	}
	let libraries = libraries.iter().map(|library| library.as_ref());
	let symbols = run(Command::new("nm")
		.args(options)
		.arg("--format=posix")
		.args(libraries));
	let mut names = HashSet::new();
	for line in symbols.lines() {
		// name type value size. A lowercase w or v is a reference that may be left unresolved.
		let mut fields = line.split(' ');
		if let (Some(name), Some(kind)) = (fields.next(), fields.next())
			&& kind.len() == 1
			&& !["w", "v"].contains(&kind)
		{
			names.insert(name.split('@').next().unwrap().to_string());
		}
	}
	names
}

fn compiler_file(name: &str) -> PathBuf {
	run(Command::new("c++").arg(format!("-print-file-name={name}")))
		.trim()
		.into()
}

fn run(command: &mut Command) -> String {
	let output = command
		.output()
		.unwrap_or_else(|e| panic!("{command:?}: {e}\nInstall binutils and g++."));
	assert!(
		output.status.success(),
		"{command:?} failed:\n{}",
		String::from_utf8_lossy(&output.stderr)
	);
	String::from_utf8_lossy(&output.stdout).into_owned()
}
