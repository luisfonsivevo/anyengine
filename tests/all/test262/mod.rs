//! Runs test262 in every engine.
//!
//! No engine passes all of it, so each has a list of known failures in `expected/`. A failure that is
//! not listed there fails the test. Set ANYENGINE_BLESS=1 to rewrite the lists.

mod runner;

use crate::ENGINES;
use anyengine::Engine;
use runner::Runner;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, atomic::AtomicUsize, atomic::Ordering::Relaxed};
use std::{env, fmt::Write as _, fs, thread, time::Duration};

const COMMIT: &str = "3bdf15a6e251c469fea90cc613486b84272785a7";
/// Left out: `staging`, which is not reviewed to the same standard, and `harness`, which tests test262.
const SUITES: [&str; 4] = ["language", "built-ins", "annexB", "intl402"];
const TIMEOUT: Duration = Duration::from_secs(60);
/// The result of a test that takes longer than that.
const HANGS: &str = "fail timed out";

pub fn check() {
	let scratch = Path::new(env!("CARGO_TARGET_TMPDIR"));
	let suite = download(scratch);
	let tests = list(&suite);
	let mut failed = Vec::new();
	let mut waiting = Vec::new();
	for &(name, new) in ENGINES {
		let known = Known::read(name);
		let (hanging, tests): (Vec<String>, Vec<String>) = tests
			.iter()
			.cloned()
			.partition(|path| known.hanging.contains(path));
		let mut results = run(new, &suite, &tests);
		retry(new, &suite, &mut results, &known.failures);
		if hanging.is_empty() {
			failed.extend((!report(name, scratch, &results)).then_some(name));
		} else {
			waiting.push((name, new, hanging, results));
		}
	}
	// A test that never returns goes on using a core, so these wait until every engine is done with the rest.
	for (name, new, hanging, mut results) in waiting {
		results.extend(run(new, &suite, &hanging));
		failed.extend((!report(name, scratch, &results)).then_some(name));
	}
	assert!(failed.is_empty(), "new failures in {}", failed.join(", "));
}

/// Downloads test262 on first use.
fn download(scratch: &Path) -> PathBuf {
	let dir = scratch.join(format!("test262-{COMMIT}"));
	if !dir.exists() {
		let url = format!("https://codeload.github.com/tc39/test262/tar.gz/{COMMIT}");
		let part = scratch.join("test262.part");
		let _ = fs::remove_dir_all(&part);
		fs::create_dir_all(&part).unwrap();
		let archive = part.join("archive");
		let ok = |command: &mut Command| assert!(command.status().unwrap().success(), "{command:?} failed");
		ok(Command::new("curl")
			.args(["-fsSL", "--retry", "5", &url, "-o"])
			.arg(&archive));
		ok(Command::new("tar").arg("-xzf").arg(&archive).arg("-C").arg(&part));
		fs::rename(part.join(format!("test262-{COMMIT}")), &dir).unwrap();
		fs::remove_dir_all(part).unwrap();
	}
	dir
}

fn list(suite: &Path) -> Vec<String> {
	fn walk(suite: &Path, dir: &Path, found: &mut Vec<String>) {
		for entry in fs::read_dir(dir).unwrap() {
			let path = entry.unwrap().path();
			let name = path.strip_prefix(suite).unwrap().to_str().unwrap();
			if path.is_dir() {
				walk(suite, &path, found);
			} else if name.ends_with(".js") && !name.contains("_FIXTURE") {
				found.push(name.into());
			}
		}
	}
	let mut found = Vec::new();
	for name in SUITES {
		walk(suite, &suite.join("test").join(name), &mut found);
	}
	found.sort();
	found
}

/// A thread that runs tests. If one of them hangs, its thread is left behind and another takes over.
struct Worker {
	paths: Sender<String>,
	answers: Receiver<String>,
}

impl Worker {
	fn start(new: fn() -> Engine, suite: &Path) -> Self {
		let ((paths, todo), (done, answers)) = (channel::<String>(), channel());
		let mut runner = Runner::new(new, suite);
		// As much stack as a main thread has.
		let thread = thread::Builder::new().stack_size(8 << 20);
		thread
			.spawn(move || todo.iter().try_for_each(|path| done.send(runner.answer(&path))))
			.unwrap();
		Worker { paths, answers }
	}

	/// Returns an answer, and whether the worker can still be used.
	fn test(&mut self, path: &str) -> (String, bool) {
		let _ = self.paths.send(path.into());
		match self.answers.recv_timeout(TIMEOUT) {
			Ok(answer) => (answer, true),
			Err(std::sync::mpsc::RecvTimeoutError::Timeout) => (HANGS.into(), false),
			Err(_) => ("fail panicked".into(), false),
		}
	}
}

/// Runs the tests on as many threads as there are cores.
fn run(new: fn() -> Engine, suite: &Path, tests: &[String]) -> BTreeMap<String, String> {
	let next = AtomicUsize::new(0);
	let results = Mutex::new(BTreeMap::new());
	thread::scope(|scope| {
		for _ in 0..thread::available_parallelism().map_or(1, |cores| cores.get()) {
			scope.spawn(|| {
				let mut worker = Worker::start(new, suite);
				while let Some(path) = tests.get(next.fetch_add(1, Relaxed)) {
					let (answer, usable) = worker.test(path);
					results.lock().unwrap().insert(path.clone(), answer);
					if !usable {
						worker = Worker::start(new, suite);
					}
				}
			});
		}
	});
	results.into_inner().unwrap()
}

/// The tests that an engine is known to fail, from its list in `expected/`.
struct Known {
	failures: BTreeSet<String>,
	/// The ones among them that never return. The list has ` hangs` after these.
	hanging: BTreeSet<String>,
}

impl Known {
	fn read(engine: &str) -> Self {
		let list = fs::read_to_string(expected(engine)).unwrap_or_default();
		let hanging = list
			.lines()
			.filter_map(|line| line.strip_suffix(" hangs"))
			.map(String::from)
			.collect();
		Known {
			failures: list
				.lines()
				.map(|line| line.trim_end_matches(" hangs").into())
				.collect(),
			hanging,
		}
	}
}

fn expected(engine: &str) -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/all/test262/expected/{engine}.txt"))
}

/// A few tests depend on timing: JavaScriptCore, for one, sometimes misses a tail call when the
/// CPU is busy. Gives unexpected failures more chances, one at a time, and names any that then pass.
fn retry(
	new: fn() -> Engine,
	suite: &Path,
	results: &mut BTreeMap<String, String>,
	known: &BTreeSet<String>,
) {
	let unexpected: Vec<String> = results
		.iter()
		.filter(|(path, r)| r.starts_with("fail") && !known.contains(*path))
		.map(|(path, _)| path.clone())
		.collect();
	if unexpected.len() > 50 {
		return; // something is broken, not flaky
	}
	for path in unexpected {
		if (0..5).any(|_| Worker::start(new, suite).test(&path).0 == "pass") {
			println!("  flaky: {path}: {}", results[&path]);
			results.insert(path, "pass".into());
		}
	}
}

fn report(engine: &str, scratch: &Path, results: &BTreeMap<String, String>) -> bool {
	let mut summary = format!("\n{engine}\n");
	let mut row = |name: &str, prefix: &str| {
		let count = |kind| {
			results
				.iter()
				.filter(|(path, r)| path.starts_with(prefix) && r.starts_with(kind))
				.count()
		};
		let (pass, fail, skip) = (count("pass"), count("fail"), count("skip"));
		let percent = 100.0 * pass as f64 / (pass + fail).max(1) as f64;
		writeln!(
			summary,
			"  {name:<10} {pass:>6} passed {fail:>6} failed {skip:>6} skipped  {percent:5.1}%"
		)
		.unwrap();
	};
	for suite in SUITES {
		row(suite, &format!("test/{suite}/"));
	}
	row("total", "");

	let details = scratch.join(format!("results-{engine}.txt"));
	fs::write(
		&details,
		results
			.iter()
			.map(|(path, result)| format!("{path}: {result}\n"))
			.collect::<String>(),
	)
	.unwrap();
	println!("{summary}  details: {}", details.display());

	let failed: BTreeSet<&str> = results
		.iter()
		.filter(|(_, r)| r.starts_with("fail"))
		.map(|(path, _)| path.as_str())
		.collect();
	if env::var_os("ANYENGINE_BLESS").is_some() {
		let hangs = |path: &str| if results[path] == HANGS { " hangs" } else { "" };
		let list: String = failed
			.iter()
			.map(|path| format!("{path}{}\n", hangs(path)))
			.collect();
		fs::write(expected(engine), list).unwrap();
		return true;
	}
	let known = Known::read(engine).failures;
	let known: BTreeSet<&str> = known.iter().map(String::as_str).collect();
	let fixed = known.difference(&failed).count();
	if fixed > 0 {
		println!("  {fixed} known failures now pass; run with ANYENGINE_BLESS=1 to update the list");
	}
	let new: Vec<String> = failed
		.difference(&known)
		.map(|path| format!("{path}: {}", results[*path]))
		.collect();
	if !new.is_empty() {
		println!(
			"  {} new failures, including:\n{}",
			new.len(),
			new[..new.len().min(40)].join("\n")
		);
	}
	new.is_empty()
}
