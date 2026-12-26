//! Builds ICU and then the JSCOnly port of WebKit, both statically.

mod util;

use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, thread};
use util::{create, download, once, out_dir, preflight, run};

struct Source {
	dir: &'static str,
	url: &'static str,
	sha256: &'static str,
}

const CLANG: Source = Source {
	dir: "clang",
	url: "https://commondatastorage.googleapis.com/chromium-browser-clang/Linux_x64/clang-llvmorg-24-init-14453-ge063be79-1.tar.xz",
	sha256: "0b76afc1a29b0583f7723e966b9b65a22b15d8fdcd38e7c567ae32343c68944d",
};
const NINJA: Source = Source {
	dir: "ninja",
	url: "https://chrome-infra-packages.appspot.com/dl/infra/3pp/tools/ninja/linux-amd64/+/version:3@1.12.1.chromium.4",
	sha256: "3f1f1cc0f69a1bcfdf67fb6c2bc7419b1dd812bb8d0e79afa9bfa8a3553b5082",
};
const WEBKIT: Source = Source {
	dir: "webkitgtk-2.54.6/root",
	url: "https://webkitgtk.org/releases/webkitgtk-2.54.6.tar.xz",
	sha256: "805aa90870a94c22832cf2630acb92af3e9ef7fc8992bc70134c443483d1ca1b",
};
const ICU: Source = Source {
	dir: "icu-74.2/root",
	url: "https://archive.ubuntu.com/ubuntu/pool/main/i/icu/icu_74.2.orig.tar.gz",
	sha256: "5e4fb11d6a3e6b85afb55de8da8a71538f1d8fd64fce893986b37d60e5bb0091",
};

fn main() {
	println!("cargo:rerun-if-changed=build");
	println!("cargo:rerun-if-changed=hmaptool");
	if env::var_os("DOCS_RS").is_some() {
		return;
	}
	preflight(&[
		"curl", "python3", "tar", "xz", "cc", "c++", "make", "cmake", "perl", "ruby", "gperf", "ar",
	]);
	let out = out_dir();
	let log = out.join("build.log");
	let _ = fs::remove_file(&log);
	let jobs = format!("-j{}", thread::available_parallelism().map_or(1, |n| n.get()));

	let bin = unpack(&CLANG, 0, &log).join("bin");
	let ninja = unpack(&NINJA, 0, &log);
	let webkit = unpack(&WEBKIT, 1, &log);
	let icu_source = unpack(&ICU, 1, &log);
	// The header map tool belongs to LLVM and is missing from WebKit's release tarball.
	fs::copy("hmaptool", webkit.join("Tools/Scripts/hmaptool")).unwrap();
	// icu/LICENSE is a link to a file outside the tarball, which ICU's makefile installs.
	fs::write(icu_source.with_file_name("LICENSE"), "").unwrap();
	let icu = out.join("icu");
	let command = |program: &Path| command(program, &bin, &ninja);

	let dir = out.join("icu-build");
	create(&dir);
	once(&out.join("icu.configured"), || {
		run(
			command(&icu_source.join("source/configure"))
				.arg(format!("--prefix={}", icu.display()))
				.args([
					"--enable-static",
					"--disable-shared",
					"--disable-tests",
					"--disable-samples",
				])
				.args(["--disable-extras", "--with-data-packaging=static"])
				.envs([("CFLAGS", "-O2"), ("CXXFLAGS", "-O2")])
				.current_dir(&dir),
			&log,
		);
	});
	once(&out.join("icu.done"), || {
		run(
			command("make".as_ref())
				.args([&jobs, "install"])
				.current_dir(&dir),
			&log,
		)
	});

	let jsc = out.join("jsc");
	create(&jsc);
	run(
		command("cmake".as_ref())
			.arg("-GNinja")
			.arg(&webkit)
			.args([
				"-DPORT=JSCOnly",
				"-DCMAKE_BUILD_TYPE=Release",
				"-DENABLE_STATIC_JSC=ON",
				"-DENABLE_API_TESTS=OFF",
			])
			.arg(format!("-DICU_ROOT={}", icu.display()))
			.arg(format!("-DCMAKE_PREFIX_PATH={}", icu.display()))
			.arg("-DCMAKE_EXE_LINKER_FLAGS=-ldl -lpthread")
			.current_dir(&jsc),
		&log,
	);
	run(
		command("ninja".as_ref())
			.args([
				&jobs,
				"JavaScriptCore",
				"JavaScriptCoreJIT",
				"LowLevelInterpreterLib",
			])
			.current_dir(&jsc),
		&log,
	);

	// WebKit's static library leaves out the last two of these, expecting a CMake parent to link
	// them. One archive with everything also spares the linker a dependency cycle.
	let library = out.join("libanyengine_jsc.a");
	let mut objects = Vec::new();
	for part in [
		"JavaScriptCore.dir",
		"JavaScriptCoreJIT.dir",
		"LowLevelInterpreterLib.dir",
	] {
		find_objects(
			&jsc.join("Source/JavaScriptCore/CMakeFiles").join(part),
			&mut objects,
		);
	}
	let _ = fs::remove_file(&library);
	run(Command::new("ar").arg("qcs").arg(&library).args(&objects), &log);

	for dir in [&out, &jsc.join("lib"), &icu.join("lib")] {
		println!("cargo:rustc-link-search=native={}", dir.display());
	}
	for name in ["anyengine_jsc", "WTF", "bmalloc", "icui18n", "icuuc", "icudata"] {
		println!("cargo:rustc-link-lib=static={name}");
	}
}

/// Stops the build with a message instead of a Rust backtrace.
fn fail(message: &str) -> ! {
	eprintln!("\nanyengine: {message}\n");
	std::process::exit(1)
}

/// Downloads, verifies and unpacks an archive. The directory only appears once it is complete.
fn unpack(source: &Source, strip: u32, log: &Path) -> PathBuf {
	let out = out_dir();
	let dir = out.join(source.dir);
	if !dir.exists() {
		let archive = out.join("archive");
		download(source.url, &archive, log);
		let found = format!("{:x}", Sha256::digest(fs::read(&archive).unwrap()));
		if found != source.sha256 {
			fs::remove_file(&archive).unwrap();
			fail(&format!(
				"{} has checksum {found}, expected {}",
				source.url, source.sha256
			));
		}
		let part = out.join("unpacking");
		let _ = fs::remove_dir_all(&part);
		create(&part);
		if source.dir == NINJA.dir {
			run(
				Command::new("python3")
					.args(["-m", "zipfile", "-e"])
					.arg(&archive)
					.arg(&part),
				log,
			);
			fs::set_permissions(part.join("ninja"), fs::Permissions::from_mode(0o755)).unwrap();
		} else {
			let strip = format!("--strip-components={strip}");
			run(
				Command::new("tar")
					.arg("-xf")
					.arg(&archive)
					.arg(strip)
					.arg("-C")
					.arg(&part),
				log,
			);
		}
		create(dir.parent().unwrap());
		fs::rename(part, &dir).unwrap();
		fs::remove_file(archive).unwrap();
	}
	dir
}

/// A command that uses the downloaded Clang and Ninja, and none of the settings of the surrounding
/// cargo build.
fn command(program: &Path, clang: &Path, ninja: &Path) -> Command {
	let mut command = Command::new(program);
	for name in [
		"CFLAGS",
		"CXXFLAGS",
		"CPPFLAGS",
		"LDFLAGS",
		"MAKEFLAGS",
		"MFLAGS",
		"TARGET",
		"HOST",
		"DEBUG",
		"PROFILE",
	] {
		command.env_remove(name);
	}
	let mut path = vec![clang.to_owned(), ninja.to_owned()];
	path.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
	command
		.env("PATH", env::join_paths(path).unwrap())
		.env("CC", clang.join("clang"))
		.env("CXX", clang.join("clang++"));
	command
}

fn find_objects(dir: &Path, found: &mut Vec<PathBuf>) {
	let Ok(entries) = fs::read_dir(dir) else {
		fail(&format!("{} is missing", dir.display()))
	};
	let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
	paths.sort();
	for path in paths {
		if path.is_dir() {
			find_objects(&path, found);
		} else if path.extension().is_some_and(|extension| extension == "o") {
			found.push(path);
		}
	}
}
