use crate::fail;
use std::env;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Cargo's directory for this build. Cargo decides when to rerun the build script, and keeps what
/// is in here until then, so an engine is compiled as often as any other native dependency.
pub fn out_dir() -> PathBuf {
	env::var_os("OUT_DIR").unwrap().into()
}

pub fn create(dir: &Path) {
	fs::create_dir_all(dir).unwrap_or_else(|e| fail(&format!("cannot create {}: {e}", dir.display())));
}

/// Refuses hosts the engine builds have never been run on, and lists every missing tool at once.
pub fn preflight(tools: &[&'static str]) {
	let (host, target) = (env::var("HOST").unwrap(), env::var("TARGET").unwrap());
	if host != "x86_64-unknown-linux-gnu" || target != host {
		fail(&format!(
			"JavaScriptCore can currently be built only on and for x86_64-unknown-linux-gnu, \
             not {host} -> {target}. The other engines work on more platforms."
		));
	}
	let path = env::var_os("PATH").unwrap_or_default();
	let missing: Vec<&'static str> = tools
		.iter()
		.copied()
		.filter(|tool| !env::split_paths(&path).any(|dir| dir.join(tool).is_file()))
		.collect();
	if !missing.is_empty() {
		let package = |tool: &&'static str| match *tool {
			"xz" => "xz-utils",
			"cc" => "gcc",
			"c++" => "g++",
			"ar" => "binutils",
			other => other,
		};
		let mut packages: Vec<&str> = missing.iter().map(package).collect();
		packages.dedup();
		fail(&format!(
			"missing build tools: {}\n    sudo apt install {}",
			missing.join(", "),
			packages.join(" ")
		));
	}
}

/// Runs a command with its output in `log`. On failure, shows the end of that log and stops.
pub fn run(command: &mut Command, log: &Path) {
	let mut file = File::options()
		.create(true)
		.append(true)
		.read(true)
		.open(log)
		.unwrap();
	let start = file.seek(SeekFrom::End(0)).unwrap();
	let status = command
		.stdin(Stdio::null())
		.stdout(file.try_clone().unwrap())
		.stderr(file.try_clone().unwrap())
		.status()
		.unwrap_or_else(|e| fail(&format!("cannot run {:?}: {e}", command.get_program())));
	if !status.success() {
		let mut bytes = Vec::new();
		file.seek(SeekFrom::Start(start)).unwrap();
		file.read_to_end(&mut bytes).unwrap();
		let text = String::from_utf8_lossy(&bytes);
		let lines: Vec<&str> = text.lines().collect();
		fail(&format!(
			"{:?} failed ({status}). Full log: {}\n\n{}",
			command.get_program(),
			log.display(),
			lines[lines.len().saturating_sub(60)..].join("\n")
		));
	}
}

/// Downloads to a temporary name first, so an interrupted build never leaves half a file behind.
pub fn download(url: &str, to: &Path, log: &Path) {
	if to.exists() {
		return;
	}
	let part = to.with_extension("part");
	run(
		Command::new("curl")
			.args(["-fsSL", "--retry", "5", "--retry-all-errors", "-o"])
			.arg(&part)
			.arg(url),
		log,
	);
	fs::rename(part, to).unwrap();
}

/// Does `work` unless an earlier run of the build script, since interrupted, already finished it.
pub fn once(done: &Path, work: impl FnOnce()) {
	if !done.exists() {
		work();
		fs::write(done, "").unwrap();
	}
}
