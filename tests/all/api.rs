//! Behaviour that must be the same in every engine.
//!
//! wasm-bindgen's own tests cover what each kind of value turns into. These cover each way that a call can
//! go, and what is different here: several engines, on several threads, in a program that isn't WebAssembly.

use crate::ENGINES;
use anyengine::Engine;
use anyengine::js_sys::{self, Array, BigInt, Function, Map, Object, Promise, Reflect, Uint8Array};
use anyengine::wasm_bindgen::TryFromJsValue;
use anyengine::wasm_bindgen::prelude::*;
use anyengine::wasm_bindgen_futures::{future_to_promise, spawn_local};
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

pub fn check() {
	for (name, new) in ENGINES {
		println!("checking the API in {name}");
		values_live_in_the_engine(&new());
		calls_every_kind_of_import(&new());
		imports_modules(&new());
		exports_functions_and_classes(&new());
		closures_run_and_are_freed(&new());
		errors_go_both_ways(&new());
		futures_run_when_told(&new());
		large_numbers_and_odd_text_survive(&new());
		slices_are_shared_as_promised(&new());
		statics_belong_to_an_engine(*new);
		survives_tampering_with_built_ins(&new());
		engines_drop_in_any_order(*new);
		works_on_many_threads(*new);
	}
	values_of_another_engine_are_refused();
	engines_can_call_each_other();
	engines_can_take_turns();
	engines_can_be_running_when_the_process_exits();
}

/// Not `js_sys::eval`, which would be one more thing that could be wrong.
fn run<'e>(js: &'e Engine, source: &str) -> JsValue<'e> {
	js.run_script(source, "test.js")
		.unwrap_or_else(|error| panic!("{error:?}"))
}

fn message(panic: Box<dyn std::any::Any + Send>) -> String {
	panic
		.downcast_ref::<String>()
		.cloned()
		.unwrap_or_else(|| panic.downcast_ref::<&str>().unwrap().to_string())
}

fn values_live_in_the_engine(js: &Engine) {
	let map = Map::new(js);
	let object = Object::new(js);
	let name = JsValue::from(js, "map");
	map.set(&object, &JsValue::from(js, "found"));
	Reflect::set(js, &js_sys::global(js), &name, &map).unwrap();
	// The same object is found again: it was never converted.
	assert_eq!(map.get(&object), "found");
	assert_ne!(map.get(&Object::new(js)), "found");
	let same = Reflect::get(js, &js_sys::global(js), &name).unwrap();
	let same: Map = same.dyn_into().unwrap();
	same.clear();
	assert_eq!(map.size(), 0);
	assert!(JsValue::from(js, 1).dyn_into::<Array>().is_err());
	assert!(map.dyn_ref::<Array>().is_none());
	// A value keeps what it is from the engine it borrows, not from any variable.
	let element = {
		let list = Array::of1(js, &JsValue::from(js, "inner"));
		list.get(0)
	};
	assert_eq!(element, "inner");
	assert!(std::ptr::eq(element.engine(), element.clone().engine()));
	assert_eq!(JsValue::from(js, 2) + JsValue::from(js, 3), 5);
	assert_eq!(&JsValue::from(js, "a") + JsValue::undefined(js), "aundefined");
	assert!(JsValue::null(js).loose_eq(&JsValue::undefined(js)));
	assert!(JsValue::from(js, None::<u32>).is_undefined() && !JsValue::null(js).clone());
	let numbers: Vec<_> = Array::from_iter(js, [1, 2, 3].map(|n| JsValue::from(js, n)))
		.iter()
		.map(|n| n.as_f64().unwrap())
		.collect();
	assert_eq!(numbers, [1.0, 2.0, 3.0]);
	// It stays alive between calls, whatever JavaScript does with it.
	let value = run(js, "var kept = { n: 1 }; const it = kept; kept = null; it");
	run(js, "for (let i = 0; i < 1e5; i++) kept = { i }");
	assert_eq!(Reflect::get(js, &value, &JsValue::from(js, "n")).unwrap(), 1.0);
}

#[wasm_bindgen]
extern "C" {
	fn double(engine: &Engine, n: f64) -> f64;
	#[wasm_bindgen(js_namespace = ["outer", "inner"])]
	fn join(engine: &Engine, parts: Vec<String>, separator: Option<&str>) -> String;
	#[wasm_bindgen(variadic)]
	fn count(engine: &Engine, items: &[JsValue]) -> u32;

	type Point;
	#[wasm_bindgen(constructor)]
	fn new(engine: &Engine, x: i32, y: i32) -> Point;
	#[wasm_bindgen(method, getter)]
	fn x(this: &Point) -> i32;
	#[wasm_bindgen(method, setter)]
	fn set_x(this: &Point, x: i32);
	#[wasm_bindgen(method)]
	fn length(this: &Point) -> f64;
	#[wasm_bindgen(static_method_of = Point)]
	fn origin(engine: &Engine) -> Point;
	#[wasm_bindgen(method, indexing_getter)]
	fn at(this: &Point, name: &str) -> Option<i32>;

	#[wasm_bindgen(thread_local_v2)]
	static LABEL: String;
	#[wasm_bindgen(thread_local_v2)]
	static MISSING: Option<String>;
}

fn calls_every_kind_of_import(js: &Engine) {
	run(
		js,
		"
		const double = (n) => n * 2;
		globalThis.outer = { inner: { join(parts, separator) { return parts.join(separator ?? this.default); }, default: '-' } };
		function count(...items) { return items.length; }
		class Point {
			constructor(x, y) { this.x = x; this.y = y; }
			length() { return Math.hypot(this.x, this.y); }
			static origin() { return new this(0, 0); }
		}
		let LABEL = 'label';
		",
	);
	assert_eq!(double(js, 21.0), 42.0);
	assert_eq!(join(js, vec!["a".into(), "b".into()], Some("+")), "a+b");
	assert_eq!(join(js, vec!["a".into(), "b".into()], None), "a-b");
	assert_eq!(
		count(
			js,
			&[JsValue::from(js, 1), JsValue::null(js), JsValue::from(js, "x")]
		),
		3
	);
	let point = Point::new(js, 3, 4);
	assert_eq!(point.length(), 5.0);
	point.set_x(0);
	assert_eq!((point.x(), point.at("y"), point.at("z")), (0, Some(4), None));
	assert_eq!(Point::origin(js).length(), 0.0);
	assert!(point.is_instance_of::<Point>() && !JsValue::from(js, 1).has_type::<Point>());
	assert_eq!(LABEL.with(js, String::clone), "label");
	assert_eq!(MISSING.with(js, Option::clone), None);
}

#[wasm_bindgen(module = "/tests/all/module.js")]
extern "C" {
	#[wasm_bindgen(js_name = default)]
	fn main_export(engine: &Engine, name: &str) -> String;
	fn next(engine: &Engine) -> u32;
	#[wasm_bindgen(js_name = renamed)]
	fn also_next(engine: &Engine) -> u32;
	#[wasm_bindgen(thread_local_v2)]
	static LIST: Vec<u32>;
}

// A module can import another one if that is named here too.
#[wasm_bindgen(module = "/tests/all/folder/numbers.js")]
extern "C" {
	#[wasm_bindgen(thread_local_v2, js_name = three)]
	static THREE: u32;
}

#[wasm_bindgen(inline_js = "let n = 10; export const bump = () => ++n;")]
extern "C" {
	fn bump(engine: &Engine) -> u32;
}

fn imports_modules(js: &Engine) {
	assert_eq!(main_export(js, "x"), "/[}]/ is not `code` x");
	assert_eq!((next(js), also_next(js), next(js)), (1, 2, 3)); // one module, evaluated once
	assert_eq!(LIST.with(js, Vec::clone), [1, 2, 3]);
	assert_eq!((bump(js), bump(js)), (11, 12));
	assert_eq!(THREE.with(js, |n| *n), 3);
}

thread_local!(static DROPPED: Cell<u32> = const { Cell::new(0) });

#[wasm_bindgen]
pub struct Counter {
	#[wasm_bindgen(readonly)]
	pub value: u32,
	#[wasm_bindgen(getter_with_clone)]
	pub name: String,
}

#[wasm_bindgen]
impl Counter {
	#[wasm_bindgen(constructor)]
	pub fn new(name: String) -> Counter {
		Counter { value: 0, name }
	}
	pub fn add(&mut self, n: u32) -> u32 {
		self.value += n;
		self.value
	}
	pub fn finish(self) -> String {
		format!("{} {}", self.name, self.value)
	}
	pub fn merge(&mut self, other: Counter) {
		self.value += other.value;
	}
}

impl Drop for Counter {
	fn drop(&mut self) {
		DROPPED.set(DROPPED.get() + 1);
	}
}

#[wasm_bindgen]
pub enum Color {
	Red = 1,
	Green = 2,
}

#[wasm_bindgen]
pub fn paint(color: Color, times: Option<u8>) -> Result<String, JsError> {
	match color {
		Color::Red => Ok("red".repeat(times.unwrap_or(1).into())),
		Color::Green => Err(JsError::new("no green")),
	}
}

#[wasm_bindgen]
pub async fn later(engine: &Engine, value: JsValue) -> Result<JsValue, JsValue> {
	let value = Promise::resolve(engine, &value).await?;
	if value.is_null() {
		Err(JsValue::from(engine, "rejected"))
	} else {
		Ok(value)
	}
}

/// JavaScript doesn't see the engine, wherever it is.
#[wasm_bindgen]
pub fn pair(first: &JsValue, engine: &Engine, second: Option<u32>) -> Array {
	Array::of2(engine, first, &JsValue::from(engine, second))
}

#[wasm_bindgen(variadic)]
pub fn total(engine: &Engine, start: f64, rest: Array) -> JsValue {
	let rest = rest.iter().map(|n| n.as_f64().unwrap());
	JsValue::from(engine, start + rest.sum::<f64>())
}

#[wasm_bindgen]
pub fn fail() {
	panic!("a panic in Rust");
}

fn exports_functions_and_classes(js: &Engine) {
	DROPPED.set(0);
	let results = run(
		js,
		"
		const { Counter, Color, paint, pair, total } = wasm_bindgen;
		const c = new Counter('c');
		const d = new Counter('d');
		const out = [c.add(2), c.add(3), c.value, c.name, c instanceof Counter, d.add(1)];
		c.name = 'new';
		c.merge(d);
		const attempt = (f) => { try { return f(); } catch (e) { return `${e.name}: ${e.message}`; } };
		out.push(attempt(() => d.value), c.finish(), attempt(() => c.finish()));
		out.push(paint(Color.Red), paint(Color.Red, 2), attempt(() => paint(Color.Green)));
		out.push(pair('p', 5).join(), pair.length, total(1, 2, 3));
		out.join('|')
		",
	);
	assert_eq!(
		results.as_string().unwrap(),
		"2|5|5|c|true|1|Error: null pointer passed to rust|new 6|Error: null pointer passed to rust|red|redred|Error: no green|p,5|0|6"
	);
	assert_eq!(DROPPED.get(), 2);
	// An object can also go to JavaScript and come back.
	let value = JsValue::from(js, Counter::new("back".into()));
	assert_eq!(Counter::try_from_js_value(value).ok().unwrap().name, "back");
}

fn closures_run_and_are_freed(js: &Engine) {
	struct Flag(Rc<Cell<bool>>);
	impl Drop for Flag {
		fn drop(&mut self) {
			self.0.set(true);
		}
	}
	let null = JsValue::null(js);
	let text = JsValue::from(js, "x");
	let mut sum = 0;
	Array::of3(
		js,
		&JsValue::from(js, 1),
		&JsValue::from(js, 2),
		&JsValue::from(js, 3),
	)
	.for_each(&mut |v, _, _| sum += v.as_f64().unwrap() as i32);
	assert_eq!(sum, 6);

	let freed = Rc::new(Cell::new(false));
	let flag = Flag(freed.clone());
	let closure = Closure::<dyn Fn(String) -> String>::new(js, move |text| {
		let _ = &flag;
		format!("<{text}>")
	});
	let function: Function = closure.as_js_value().clone().unchecked_into();
	assert_eq!(function.call1(&null, &text).unwrap(), "<x>");
	drop(closure);
	assert!(freed.get());
	let error = function.call1(&null, &text).unwrap_err();
	assert!(format!("{error:?}").contains("after being dropped"));

	// It can get the engine, and hold values that are saved.
	let saved = Array::new(js).save();
	let list = saved.get(js);
	let push = Closure::<dyn Fn(_, _) -> _>::new(js, move |engine: &Engine, value: JsValue| {
		let list = saved.get(engine);
		list.push(&value);
		list.push(&JsValue::from(engine, list.length()))
	});
	let push: Function = push.into_js_value().unchecked_into();
	assert_eq!(push.call1(&null, &text).unwrap(), 2);
	assert_eq!(list.join(","), "x,1");

	// Rust, JavaScript, Rust, JavaScript, Rust, ..
	fn nest(js: &Engine, depth: u32) -> u32 {
		let mut result = 0;
		let mut inner = || result = if depth == 0 { 0 } else { nest(js, depth - 1) + 1 };
		let call: Function = js_sys::eval(js, "(f) => { f(); }").unwrap().unchecked_into();
		Closure::<dyn FnMut()>::scoped(js, &mut inner, |f| {
			call.call1(&JsValue::null(js), f).unwrap();
		});
		result
	}
	assert_eq!(nest(js, 20), 20);
	// One that JavaScript owns is freed with the engine, if not before.
	let freed = Rc::new(Cell::new(false));
	let engine = ENGINES[0].1();
	let flag = Flag(freed.clone());
	let value = Closure::<dyn Fn()>::new(&engine, move || _ = &flag).into_js_value();
	Reflect::set(
		&engine,
		&js_sys::global(&engine),
		&JsValue::from(&engine, "f"),
		&value,
	)
	.unwrap();
	drop(value);
	assert!(!freed.get());
	drop(engine);
	assert!(freed.get());
}

#[wasm_bindgen]
extern "C" {
	#[wasm_bindgen(catch)]
	fn risky(engine: &Engine, kind: &str) -> Result<u32, JsValue>;
	#[wasm_bindgen(js_name = risky)]
	fn risky_uncaught(engine: &Engine, kind: &str) -> u32;
}

fn errors_go_both_ways(js: &Engine) {
	run(
		js,
		"
		const risky = (kind) => {
			if (kind === 'throw') throw new RangeError('too far');
			if (kind === 'panic') wasm_bindgen.fail();
			if (kind === 'caught') { try { wasm_bindgen.fail(); } catch (e) { return e.message.length; } }
			return 7;
		};
		",
	);
	let hook = std::panic::take_hook();
	std::panic::set_hook(Box::new(|_| {}));
	assert_eq!(risky(js, "fine").unwrap(), 7);
	assert_eq!(risky(js, "caught").unwrap(), "a panic in Rust".len() as u32);
	let error: js_sys::Error = risky(js, "throw").unwrap_err().dyn_into().unwrap();
	assert!(error.is_instance_of::<js_sys::RangeError>());
	assert_eq!(error.message(), "too far");
	let error: js_sys::Error = risky(js, "panic").unwrap_err().dyn_into().unwrap();
	assert_eq!(error.name(), "PanicError");
	assert_eq!(error.message(), "a panic in Rust");
	// An exception that nothing catches is a panic.
	let panic = catch_unwind(AssertUnwindSafe(|| risky_uncaught(js, "throw")));
	assert!(message(panic.unwrap_err()).contains("too far"));
	// A panic stays the same panic.
	let panic = catch_unwind(AssertUnwindSafe(|| risky_uncaught(js, "panic")));
	assert_eq!(message(panic.unwrap_err()), "a panic in Rust");
	// Between the two, both unwind Rust code that JavaScript called, dropping what it has.
	let freed = Rc::new(());
	let held = freed.clone();
	let nested = Closure::<dyn Fn(_)>::new(js, move |engine: &Engine| {
		let _held = held.clone();
		risky_uncaught(engine, "throw");
	});
	let nested: Function = nested.into_js_value().unchecked_into();
	let error = nested.call0(&JsValue::undefined(js)).unwrap_err();
	assert!(error.is_instance_of::<js_sys::RangeError>());
	assert_eq!(Rc::strong_count(&freed), 2);
	std::panic::set_hook(hook);
	assert_eq!(risky_uncaught(js, "fine"), 7);
	// Which file a script's error came from.
	let error = js.run_script("throw new Error", "named.js").unwrap_err();
	let stack = Reflect::get(js, &error, &JsValue::from(js, "stack"))
		.unwrap()
		.as_string()
		.unwrap();
	assert!(stack.contains("named.js"), "{stack}");
	assert!(js.run_script("let =", "bad.js").is_err());
}

#[wasm_bindgen]
extern "C" {
	#[wasm_bindgen(catch, js_name = twiceLater)]
	async fn twice_later(engine: &Engine, n: u32) -> Result<JsValue, JsValue>;
}

fn futures_run_when_told(js: &Engine) {
	run(
		js,
		"globalThis.twiceLater = async (n) => { if (n) return n * 2; throw 'zero'; }",
	);
	assert_eq!(js.block_on(twice_later(js, 4)).unwrap(), 8);
	assert_eq!(js.block_on(twice_later(js, 0)).unwrap_err(), "zero");
	let log = Rc::new(RefCell::new(Vec::new()));
	let writes = log.clone();
	let one = JsValue::from(js, 1).save();
	spawn_local(js, async move |js| {
		let promise = js_sys::eval(js, "(async () => { await 0; await 0; return 5; })()").unwrap();
		// Values can be held while waiting.
		let one = one.get(js);
		let value = promise.unchecked_into::<Promise>().await.unwrap();
		assert_eq!(value + one, 6.0);
		writes.borrow_mut().push("task");
	});
	run(
		js,
		"var seen = []; Promise.resolve().then(() => seen.push('job'))",
	);
	// No job or task runs until it is told to.
	assert_eq!(js_sys::eval(js, "seen.length").unwrap(), 0);
	log.borrow_mut().push("start");
	js.run_jobs();
	assert_eq!(*log.borrow(), ["start", "task"]);
	assert_eq!(js_sys::eval(js, "seen.join()").unwrap(), "job");
	run(
		js,
		"
		wasm_bindgen.later(1).then((v) => seen.push(v));
		wasm_bindgen.later(null).catch((e) => seen.push(e));
		",
	);
	js.run_jobs();
	assert_eq!(js_sys::eval(js, "seen.join()").unwrap(), "job,1,rejected");

	// A future that borrows things, with others that do so too.
	let text = String::from("text");
	let joined = js.block_on(async {
		let a = Promise::resolve(js, &JsValue::from(js, &text));
		let b: Promise = js_sys::eval(js, "Promise.reject(7)").unwrap().unchecked_into();
		(a.await.unwrap(), b.await.unwrap_err())
	});
	assert!(joined.0 == text && joined.1 == 7);
	let promise = future_to_promise(js, async |js| Err(JsValue::from(js, "no")));
	assert_eq!(js.block_on(promise).unwrap_err(), "no");
	// Something else can be what wakes it.
	let (send, receive) = std::sync::mpsc::channel::<std::task::Waker>();
	let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
	let sets = done.clone();
	let thread = std::thread::spawn(move || {
		let waker = receive.recv().unwrap();
		sets.store(true, std::sync::atomic::Ordering::SeqCst);
		waker.wake();
	});
	js.block_on(std::future::poll_fn(|context| {
		if done.load(std::sync::atomic::Ordering::SeqCst) {
			return std::task::Poll::Ready(());
		}
		let _ = send.send(context.waker().clone());
		std::task::Poll::Pending
	}));
	thread.join().unwrap();
	// A task that is not done is dropped with its engine.
	let held = Rc::new(());
	let holds = held.clone();
	let engine = ENGINES[0].1();
	spawn_local(&engine, async move |js| {
		let never: Promise = js_sys::eval(js, "new Promise(() => {})")
			.unwrap()
			.unchecked_into();
		let _ = never.await;
		drop(holds);
	});
	engine.run_jobs();
	assert_eq!(Rc::strong_count(&held), 2);
	drop(engine);
	assert_eq!(Rc::strong_count(&held), 1);
}

fn large_numbers_and_odd_text_survive(js: &Engine) {
	let same: Function = js_sys::eval(js, "(v) => v").unwrap().unchecked_into();
	fn call<'e>(f: &Function<'e>, value: JsValue<'e>) -> JsValue<'e> {
		f.call1(&value, &value).unwrap()
	}
	let same = |value| call(&same, value);
	assert_eq!(
		u64::try_from(same(JsValue::from(js, u64::MAX))).unwrap(),
		u64::MAX
	);
	assert_eq!(
		i64::try_from(same(JsValue::from(js, i64::MIN))).unwrap(),
		i64::MIN
	);
	assert_eq!(
		u128::try_from(same(JsValue::from(js, u128::MAX))).unwrap(),
		u128::MAX
	);
	assert_eq!(
		BigInt::from(js, u64::MAX).to_string(10).unwrap(),
		"18446744073709551615"
	);
	assert_eq!(
		format!("{:#x} {}", BigInt::from(js, 255), -BigInt::from(js, 7)),
		"0xff -7"
	);
	assert!(same(JsValue::from(js, f64::NAN)).as_f64().unwrap().is_nan());
	assert!(same(JsValue::from(js, -0.0)).as_f64().unwrap().is_sign_negative());
	for text in ["", "a\0b", "h\u{e9} \u{1f600}", &"x".repeat(1 << 20)] {
		assert_eq!(same(JsValue::from(js, text)).as_string().unwrap(), text);
	}
	assert_eq!(
		js_sys::eval(js, "'a\\ud800b'").unwrap().as_string().unwrap(),
		"a\u{fffd}b"
	);
}

#[wasm_bindgen]
extern "C" {
	fn reverse(engine: &Engine, bytes: &mut [u8]) -> Uint8Array;
	#[wasm_bindgen(js_name = reverse)]
	fn reverse_copy(engine: &Engine, bytes: &[u8]) -> Uint8Array;
}

fn slices_are_shared_as_promised(js: &Engine) {
	run(js, "const reverse = (bytes) => bytes.reverse()");
	let mut bytes = [1, 2, 3];
	let kept = reverse(js, &mut bytes);
	assert_eq!(bytes, [3, 2, 1]);
	// Rust's memory isn't JavaScript's to change once the call is over.
	kept.fill(9, 0, 3);
	assert_eq!(bytes, [3, 2, 1]);
	assert_eq!(reverse_copy(js, &bytes).to_vec(), [1, 2, 3]);
	assert_eq!(bytes, [3, 2, 1]);
	let mut copied = [0; 3];
	Uint8Array::from(js, &bytes[..]).copy_to(&mut copied);
	assert_eq!(copied, bytes);
	assert_eq!(unsafe { Uint8Array::view(js, &bytes) }.to_vec(), bytes);
}

fn statics_belong_to_an_engine(new: fn() -> Engine) {
	let (a, b) = (new(), new());
	run(&a, "var LABEL = 'a'");
	run(&b, "var LABEL = 'b'");
	for (js, label) in [(&a, "a"), (&b, "b"), (&a, "a")] {
		assert_eq!(LABEL.with(js, String::clone), label);
		assert_eq!(js_sys::eval(js, "LABEL").unwrap(), label);
	}
	assert_eq!(js_type(&b, "MISSING"), "undefined");
}

fn text(js: &Engine, source: &str) -> String {
	run(js, source).as_string().unwrap()
}

fn js_type(js: &Engine, name: &str) -> String {
	text(js, &format!("typeof {name}"))
}

fn survives_tampering_with_built_ins(js: &Engine) {
	run(
		js,
		"
		String = Array = Uint8Array = Map = Error = JSON.parse = JSON.stringify = null;
		Object.defineProperty = Reflect.apply = null;
		for (const C of [Object, Number, BigInt, RegExp, Set, WeakMap]) {
			for (const key of ['get', 'set', 'has', 'delete', 'add', 'toString', 'exec'])
				delete C.prototype[key];
		}
		const list = Object.getPrototypeOf([]);
		for (const key of Reflect.ownKeys(list)) delete list[key];
		Object.setPrototypeOf(list, { set 0(v) { throw 'setter'; }, set 1(v) { throw 'setter'; } });
		",
	);
	assert_eq!(JsValue::from(js, "text").as_string().unwrap(), "text");
	assert!(js_sys::eval(js, "[1, 'a']").unwrap().is_object());
	let closure = Closure::<dyn Fn(u32) -> u32>::new(js, |n| n + 1);
	let f: &Function = closure.as_js_value().unchecked_ref();
	let one = JsValue::from(js, 1);
	assert_eq!(f.call1(&one, &one).unwrap(), 2.0);
	assert_eq!(js_type(js, "globalThis.__anyengine_print"), "undefined");
	assert_eq!(
		text(
			js,
			"`${Object.getOwnPropertyDescriptor(globalThis, 'wasm_bindgen').enumerable}`"
		),
		"false"
	);
}

fn engines_drop_in_any_order(new: fn() -> Engine) {
	let (a, b, c) = (new(), new(), new());
	run(&a, "globalThis.x = 'a'; Array.prototype.p = 1");
	run(&b, "globalThis.x = 'b'");
	assert_eq!(js_type(&c, "x"), "undefined");
	assert_eq!(js_type(&c, "[].p"), "undefined");
	let outlives = Object::new(&a).save();
	drop(a);
	drop(outlives);
	assert_eq!(text(&b, "x"), "b");
	drop(b);
	run(&c, "1");
	drop(c);
	run(&new(), "2");
}

fn works_on_many_threads(new: fn() -> Engine) {
	let threads: Vec<_> = (0..4)
		.map(|n| {
			std::thread::spawn(move || {
				let js = new();
				run(
					&js,
					"const double = (n) => { let t = 0; for (let i = 0; i < 1e5; i++) t += i % 7; return n * 2 + t * 0; }",
				);
				(0..100).map(|i| double(&js, (n + i) as f64)).sum::<f64>()
			})
		})
		.collect();
	for (n, thread) in threads.into_iter().enumerate() {
		assert_eq!(thread.join().unwrap(), (n * 200 + 9900) as f64);
	}
}

fn values_of_another_engine_are_refused() {
	let hook = std::panic::take_hook();
	std::panic::set_hook(Box::new(|_| {}));
	let all: Vec<Engine> = ENGINES.iter().map(|(_, new)| new()).collect();
	for a in &all {
		let value = Object::new(a);
		for b in all.iter().filter(|b| !std::ptr::eq(a, *b)) {
			let used = catch_unwind(AssertUnwindSafe(|| Array::new(b).push(&value)));
			assert!(message(used.unwrap_err()).contains("another JavaScript engine"));
			let used = catch_unwind(AssertUnwindSafe(|| drop(value.save().get(b))));
			assert!(message(used.unwrap_err()).contains("another JavaScript engine"));
		}
	}
	std::panic::set_hook(hook);
}

fn engines_can_call_each_other() {
	let all: Vec<Engine> = ENGINES.iter().map(|(_, new)| new()).collect();
	for a in &all {
		for b in all.iter().filter(|b| !std::ptr::eq(a, *b)) {
			let array = Array::of2(a, &JsValue::from(a, 6), &JsValue::from(a, 7));
			let mut product = JsValue::from(b, 1);
			array.for_each(&mut |n, _, _| product = &product * JsValue::from(b, n.as_f64()));
			assert_eq!(product, 42);
			assert_eq!(array.length(), 2);
		}
	}
	// Drop them in a different order from the one they were created in.
	let mut all = all;
	while !all.is_empty() {
		all.remove(all.len() / 2);
	}
}

/// Each call goes to the engine that its values are from, however they alternate.
fn engines_can_take_turns() {
	let all: Vec<Engine> = ENGINES.iter().map(|(_, new)| new()).collect();
	let mut sums: Vec<_> = all.iter().map(|js| JsValue::from(js, 0)).collect();
	for n in 0..100 {
		for (js, sum) in all.iter().zip(&mut sums) {
			*sum = &*sum + JsValue::from(js, n);
		}
	}
	assert!(sums.iter().all(|sum| *sum == 4950));
}

/// Nothing stops these engines, so this process ends with all of them running. If one cannot cope
/// with that, the process crashes on exit and `cargo test` reports it.
fn engines_can_be_running_when_the_process_exits() {
	let (ready, wait) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let all: Vec<Engine> = ENGINES.iter().map(|(_, new)| new()).collect();
		for js in &all {
			run(js, "var a = []; for (let i = 0; i < 1e5; i++) a.push({i})");
		}
		ready.send(()).unwrap();
		loop {
			std::thread::park();
		}
	});
	wait.recv().unwrap();
}
