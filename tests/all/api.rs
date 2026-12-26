//! Behaviour that must be identical in every engine.

use crate::ENGINES;
use anyengine::{Engine, Value};
use std::{cell::RefCell, rc::Rc};

pub fn check() {
	converts_every_kind_of_value();
	reports_errors();
	keeps_state_and_recovers_from_errors();
	engines_are_isolated_and_drop_in_any_order();
	runs_promise_jobs_before_returning();
	captures_console();
	hides_its_own_helpers();
	survives_tampering_with_built_ins();
	works_on_many_threads();
	engines_run_side_by_side();
	a_console_callback_can_use_another_engine();
	engines_can_be_running_when_the_process_exits();
}

fn converts_every_kind_of_value() {
	for &(engine, new) in ENGINES {
		let cases = [
			("undefined", Value::Undefined),
			("null", Value::Null),
			("1 < 2", Value::Bool(true)),
			("8+8", Value::Number(16.0)),
			("0.1+0.2", Value::Number(0.1 + 0.2)),
			("-1/0", Value::Number(f64::NEG_INFINITY)),
			("1e21", Value::Number(1e21)),
			("2n**70n", Value::BigInt("1180591620717411303424".into())),
			("'h\u{e9} \u{1f600}'", Value::String("h\u{e9} \u{1f600}".into())),
			("'a\\0b'", Value::String("a\0b".into())),
			("'\\ud800'", Value::String("\u{fffd}".into())),
			("''", Value::String("".into())),
			("({a:[1,'x']})", Value::Json(r#"{"a":[1,"x"]}"#.into())),
			("Symbol('s')", Value::Other("Symbol(s)".into())),
			("let o={}; o.o=o; o", Value::Other("[object Object]".into())),
		];
		for (source, expected) in cases {
			assert_eq!(new().eval(source).unwrap(), expected, "{engine}: {source}");
		}
		assert!(matches!(new().eval("0/0"), Ok(Value::Number(n)) if n.is_nan()));
		assert!(matches!(new().eval("-0"), Ok(Value::Number(n)) if n == 0.0 && n.is_sign_negative()));
		assert!(matches!(new().eval("(function f(){})"), Ok(Value::Other(_))));
	}
}

fn reports_errors() {
	for (engine, new) in ENGINES {
		let name = |source| new().eval(source).unwrap_err().name;
		assert_eq!(name("let ="), "SyntaxError");
		assert_eq!(name("nope"), "ReferenceError");
		assert_eq!(name("null.x"), "TypeError");
		assert_eq!(name("class Mine extends Error {}; throw new Mine('m')"), "Mine");
		assert_eq!(name("throw 5"), "");
		assert!(!name("(function f(){ f() })()").is_empty()); // the class differs between engines
		let error = new().eval("throw new RangeError('too far')").unwrap_err();
		assert_eq!(error.to_string(), "RangeError: too far");
		let error = new()
			.eval_with_filename("throw new Error", "named.js")
			.unwrap_err();
		assert!(error.stack.contains("named.js"), "{engine}: {}", error.stack);
	}
}

fn keeps_state_and_recovers_from_errors() {
	for (_, new) in ENGINES {
		let mut js = new();
		js.eval("let x = 1; var y = 2; const f = () => x + y;").unwrap();
		js.eval("throw 1").unwrap_err();
		js.eval_with_filename("x = 40", "set.js").unwrap();
		assert_eq!(js.eval("f()").unwrap(), Value::Number(42.0));
	}
}

fn engines_are_isolated_and_drop_in_any_order() {
	for (_, new) in ENGINES {
		let (mut a, mut b, mut c) = (new(), new(), new());
		a.eval("globalThis.x = 'a'; Array.prototype.p = 1").unwrap();
		b.eval("globalThis.x = 'b'").unwrap();
		assert_eq!(
			c.eval("typeof x + [].p").unwrap(),
			Value::String("undefinedundefined".into())
		);
		drop(a);
		assert_eq!(b.eval("x").unwrap(), Value::String("b".into()));
		drop(b);
		assert_eq!(c.eval("1").unwrap(), Value::Number(1.0));
		drop(c);
		assert_eq!(new().eval("2").unwrap(), Value::Number(2.0));
	}
}

fn runs_promise_jobs_before_returning() {
	for (_, new) in ENGINES {
		let mut js = new();
		js.eval("var out = []; (async () => { out.push(1); await 0; await 0; out.push(3) })(); out.push(2)")
			.unwrap();
		assert_eq!(js.eval("out").unwrap(), Value::Json("[1,2,3]".into()));
		js.eval("Promise.resolve().then(() => { out.push(4) }); throw 1")
			.unwrap_err();
		assert_eq!(js.eval("out.length").unwrap(), Value::Number(4.0));
	}
}

fn captures_console() {
	for (_, new) in ENGINES {
		let lines = Rc::new(RefCell::new(Vec::new()));
		let mut js = new();
		let sink = lines.clone();
		js.on_console(move |line| sink.borrow_mut().push(line.to_string()));
		js.eval("console.log(8+8); console.error('a', {b: 1}, null, undefined, 2n)")
			.unwrap();
		js.eval("Promise.resolve().then(() => console.log('later'))")
			.unwrap();
		assert_eq!(*lines.borrow(), ["16", "a {\"b\":1} null undefined 2", "later"]);
	}
}

fn hides_its_own_helpers() {
	for (_, new) in ENGINES {
		assert_eq!(
			new().eval("typeof __anyengine_print").unwrap(),
			Value::String("undefined".into())
		);
		assert_eq!(
			new().eval("Object.keys(globalThis).includes('console')").unwrap(),
			Value::Bool(false)
		);
	}
}

fn survives_tampering_with_built_ins() {
	for (_, new) in ENGINES {
		let mut js = new();
		js.eval("String = JSON.stringify = Object.is = null; Object.defineProperty = null")
			.unwrap();
		assert_eq!(js.eval("[1]").unwrap(), Value::Json("[1]".into()));
	}
}

fn works_on_many_threads() {
	for (_, new) in ENGINES {
		let threads: Vec<_> = (0..4)
			.map(|n| {
				std::thread::spawn(move || {
					new()
						.eval(&format!("let t=0; for (let i=0;i<1e5;i++) t+=i%7; t*0+{n}"))
						.unwrap()
				})
			})
			.collect();
		for (n, thread) in threads.into_iter().enumerate() {
			assert_eq!(thread.join().unwrap(), Value::Number(n as f64));
		}
	}
}

fn engines_run_side_by_side() {
	let mut all: Vec<(&str, Engine)> = ENGINES.iter().map(|&(engine, new)| (engine, new())).collect();
	for round in 0..3 {
		for (_, js) in &mut all {
			js.eval(&format!(
				"globalThis.n = (globalThis.n ?? 0) + {round}; Array.from({{length: 1e4}}, (_, i) => ({{i}}))"
			))
			.unwrap();
		}
	}
	for (engine, js) in &mut all {
		assert_eq!(js.eval("n").unwrap(), Value::Number(3.0), "{engine}");
	}
	// Drop them in a different order from the one they were created in.
	while !all.is_empty() {
		all.remove(all.len() / 2);
	}
}

fn a_console_callback_can_use_another_engine() {
	for &(outer, new_outer) in ENGINES {
		for &(inner, new_inner) in ENGINES.iter().filter(|(inner, _)| *inner != outer) {
			let seen = Rc::new(RefCell::new(Vec::new()));
			let (mut js, sink) = (new_outer(), seen.clone());
			js.on_console(move |line| sink.borrow_mut().push(new_inner().eval(line).unwrap()));
			js.eval("console.log('6 * 7')").unwrap();
			assert_eq!(*seen.borrow(), [Value::Number(42.0)], "{outer} calling {inner}");
		}
	}
}

/// Nothing stops these engines, so this process ends with all of them running. If one cannot cope
/// with that, the process crashes on exit and `cargo test` reports it.
fn engines_can_be_running_when_the_process_exits() {
	let (ready, wait) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let mut all: Vec<Engine> = ENGINES.iter().map(|(_, new)| new()).collect();
		for js in &mut all {
			js.eval("var a = []; for (let i = 0; i < 1e5; i++) a.push({i})")
				.unwrap();
		}
		ready.send(()).unwrap();
		loop {
			std::thread::park();
		}
	});
	wait.recv().unwrap();
}
