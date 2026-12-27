//! Runs one test262 file.

use anyengine::Engine;
use anyengine::js_sys::{Reflect, global};
use anyengine::wasm_bindgen::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::{cell::RefCell, fs, rc::Rc};

/// What test262 expects of its host. Everything on `$262` needs an engine's internals rather
/// than running scripts, so touching any of it marks the test as skipped.
const HOST: &str = "
    var $262 = { global: globalThis };
    for (const name of ['createRealm', 'detachArrayBuffer', 'evalScript', 'gc', 'agent', 'IsHTMLDDA', 'AbstractModuleSource'])
        Object.defineProperty($262, name, { get() { print('anyengine:unsupported $262.' + name); throw 'unsupported'; } });
";
const UNSUPPORTED: &str = "anyengine:unsupported ";

enum Outcome {
	Pass,
	Skip(String),
	Fail(String),
}
use Outcome::{Fail, Pass, Skip};

struct Metadata {
	flags: Vec<String>,
	includes: Vec<String>,
	/// The error class that a negative test must throw.
	negative: Option<String>,
}

impl Metadata {
	fn parse(source: &str) -> Self {
		let yaml = source
			.split_once("/*---")
			.and_then(|(_, rest)| rest.split_once("---*/"))
			.map_or("", |(yaml, _)| yaml);
		let lines: Vec<&str> = yaml.split(['\n', '\r']).collect();
		// Lists are written either as `key: [a, b]` or as one `- item` per line.
		let list = |key: &str| {
			let Some(at) = lines.iter().position(|line| line.starts_with(key)) else {
				return Vec::new();
			};
			let mut text = lines[at][key.len()..].to_string();
			for line in lines[at + 1..]
				.iter()
				.take_while(|line| line.is_empty() || line.starts_with([' ', '-']))
			{
				text.push(',');
				text.push_str(line.trim().trim_start_matches("- "));
			}
			text.split([',', '[', ']'])
				.map(|item| item.trim().to_string())
				.filter(|item| !item.is_empty())
				.collect()
		};
		let negative = lines
			.iter()
			.position(|line| line.starts_with("negative:"))
			.and_then(|at| {
				lines[at + 1..]
					.iter()
					.find_map(|line| line.trim().strip_prefix("type:"))
					.map(|name| name.trim().into())
			});
		Metadata {
			flags: list("flags:"),
			includes: list("includes:"),
			negative,
		}
	}

	fn has(&self, flag: &str) -> bool {
		self.flags.iter().any(|f| f == flag)
	}
}

pub struct Runner {
	new: fn() -> Engine,
	root: PathBuf,
	harness: HashMap<String, String>,
}

impl Runner {
	pub fn new(new: fn() -> Engine, root: &Path) -> Self {
		Runner {
			new,
			root: root.into(),
			harness: HashMap::new(),
		}
	}

	/// Returns `pass`, `skip <reason>` or `fail <reason>`.
	pub fn answer(&mut self, path: &str) -> String {
		match self.test(path) {
			Pass => "pass".into(),
			Skip(reason) => format!("skip {reason}"),
			Fail(reason) => format!("fail {}", reason.replace(['\n', '\r'], " ")),
		}
	}

	fn harness(&mut self, name: &str) -> &str {
		let path = self.root.join("harness").join(name);
		self.harness
			.entry(name.into())
			.or_insert_with(|| fs::read_to_string(path).unwrap())
	}

	fn test(&mut self, path: &str) -> Outcome {
		let source = fs::read_to_string(self.root.join(path)).unwrap();
		let metadata = Metadata::parse(&source);
		// anyengine evaluates scripts and has no module loader, so skip whatever loads another file.
		let imports_file =
			source.contains("import") && ["'./", "\"./", "_FIXTURE"].iter().any(|s| source.contains(s));
		if metadata.has("module") || imports_file {
			return Skip("modules".into());
		}
		if metadata.has("CanBlockIsFalse") {
			return Skip("needs a thread that cannot block".into());
		}
		// Tests run in both sloppy and strict mode unless they say otherwise.
		let modes: &[bool] = match () {
			_ if metadata.has("raw") || metadata.has("noStrict") => &[false],
			_ if metadata.has("onlyStrict") => &[true],
			_ => &[false, true],
		};
		for &strict in modes {
			let text = if strict {
				format!("\"use strict\";\n{source}")
			} else {
				source.clone()
			};
			match self.run(path, &text, &metadata) {
				Pass => {}
				Fail(reason) => {
					return Fail(format!("{}: {reason}", if strict { "strict" } else { "sloppy" }));
				}
				skip => return skip,
			}
		}
		Pass
	}

	fn run(&mut self, path: &str, source: &str, metadata: &Metadata) -> Outcome {
		let output = Rc::new(RefCell::new(Vec::<String>::new()));
		let js = (self.new)();
		let sink = output.clone();
		let print = move |line: JsValue| sink.borrow_mut().push(line.as_string().unwrap_or_default());
		let print = Closure::<dyn Fn(_)>::new(&js, print).into_js_value();
		Reflect::set(&js, &global(&js), &JsValue::from(&js, "print"), &print).unwrap();

		let result = self.prepare(&js, metadata).map_err(|e| format!("harness: {e}"));
		let result = match result {
			Err(e) => Err(e),
			Ok(()) => match (js.run_script(source, path), &metadata.negative) {
				(Ok(_), None) => Ok(()),
				(Err(e), Some(expected)) if class(&e) == *expected => Ok(()),
				(Err(e), Some(expected)) => Err(format!("expected {expected}, got {}", describe(&e))),
				(Err(e), None) => Err(describe(&e)),
				(Ok(_), Some(expected)) => Err(format!("expected {expected}, but nothing was thrown")),
			},
		};

		js.run_jobs();
		let output = output.borrow();
		if let Some(what) = output.iter().find_map(|line| line.strip_prefix(UNSUPPORTED)) {
			return Skip(what.into());
		}
		if let Err(reason) = result {
			return Fail(reason);
		}
		if metadata.has("async") {
			return match output.iter().find(|line| line.starts_with("Test262:Async")) {
				Some(line) if line == "Test262:AsyncTestComplete" => Pass,
				Some(line) => Fail(line.clone()),
				None => Fail("async test never finished".into()),
			};
		}
		Pass
	}

	fn prepare(&mut self, js: &Engine, metadata: &Metadata) -> Result<(), String> {
		if metadata.has("raw") {
			return Ok(());
		}
		let run = |source: &str, name: &str| {
			let result = js.run_script(source, name);
			result.map(drop).map_err(|e| describe(&e))
		};
		run(HOST, "host.js")?;
		let standard = ["assert.js", "sta.js"]
			.into_iter()
			.chain(metadata.has("async").then_some("doneprintHandle.js"));
		for name in standard.chain(metadata.includes.iter().map(String::as_str)) {
			run(self.harness(name), name)?;
		}
		Ok(())
	}
}

/// The name of what `error` was made with.
fn class(error: &JsValue) -> String {
	property(error, "constructor")
		.and_then(|constructor| property(&constructor, "name"))
		.and_then(|name| name.as_string())
		.unwrap_or_default()
}

fn property<'e>(object: &JsValue<'e>, name: &str) -> Option<JsValue<'e>> {
	Reflect::get(object.engine(), object, &JsValue::from(object.engine(), name)).ok()
}

fn describe(error: &JsValue) -> String {
	match property(error, "message").and_then(|message| message.as_string()) {
		Some(message) => format!("{}: {message}", class(error)),
		None => format!("{error:?}"),
	}
}
