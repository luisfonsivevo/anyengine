//! Connects wasm-bindgen to JavaScript engines in this program.
//!
//! In WebAssembly, a call to JavaScript is a call to a wasm import, whose arguments are a few numbers.
//! Here, those numbers go into the engine's slots, and `glue.js` is told which function to call. It learns
//! what they mean from the same descriptions that the `wasm-bindgen` command reads out of a wasm file. A
//! call to Rust is the same in the other direction.

extern crate std;

use crate::__rt::{__wbindgen_free, __wbindgen_malloc, WasmPtr, WasmWord, JSIDX_RESERVED};
use crate::convert::{FromWasmAbi, RefFromWasmAbi, WasmAbi, WasmRet};
use crate::describe::{inform, WasmDescribe};
use crate::JsValue;
use anyengine_backend::{Backend, Host, Start, COMPLETED, FAILED, SLOTS};
use std::any::Any;
use std::boxed::Box;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::format;
use std::mem::ManuallyDrop;
use std::ops::Deref;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::string::{String, ToString};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, RwLock};
use std::vec::Vec;

#[path = "program.rs"]
mod program;
#[path = "registry.rs"]
mod registry;
pub use registry::{Describe, Export};

/// A value that takes up one slot.
pub trait Slot: Sized {
	fn to_bits(self) -> u64;
	fn from_bits(bits: u64) -> Self;
}

macro_rules! slots {
	($($ty:ty: |$value:ident| $to:expr, |$bits:ident| $from:expr;)*) => {$(
		impl Slot for $ty {
			#[inline]
			fn to_bits(self) -> u64 {
				let $value = self;
				$to
			}
			#[inline]
			fn from_bits($bits: u64) -> Self {
				$from
			}
		}
	)*};
}

slots! {
	u32: |v| v as u64, |b| b as u32;
	i32: |v| v as u32 as u64, |b| b as i32;
	u64: |v| v, |b| b;
	i64: |v| v as u64, |b| b as i64;
	f32: |v| f32::to_bits(v) as u64, |b| f32::from_bits(b as u32);
	f64: |v| f64::to_bits(v), |b| f64::from_bits(b);
	(): |_v| 0, |_b| ();
	usize: |v| f64::to_bits(v as f64), |b| f64::from_bits(b) as usize;
	WasmWord: |v| Slot::to_bits(v.into_usize()), |b| WasmWord::from_usize(Slot::from_bits(b));
}

impl<T> Slot for WasmPtr<T> {
	#[inline]
	fn to_bits(self) -> u64 {
		Slot::to_bits(self.into_usize())
	}
	#[inline]
	fn from_bits(bits: u64) -> Self {
		WasmPtr::from_usize(Slot::from_bits(bits))
	}
}

/// A value that a function returns, in up to four slots.
pub trait Ret {
	unsafe fn put(self, slots: *mut u64);
	unsafe fn take(slots: *const u64) -> Self;
}

impl<T: Slot> Ret for T {
	#[inline]
	unsafe fn put(self, slots: *mut u64) {
		*slots = self.to_bits();
	}
	#[inline]
	unsafe fn take(slots: *const u64) -> Self {
		T::from_bits(*slots)
	}
}

impl<T: WasmAbi> Ret for WasmRet<T> {
	#[inline]
	unsafe fn put(self, slots: *mut u64) {
		let (a, b, c, d) = self.join().split();
		*slots = a.to_bits();
		*slots.add(1) = b.to_bits();
		*slots.add(2) = c.to_bits();
		*slots.add(3) = d.to_bits();
	}
	#[inline]
	unsafe fn take(slots: *const u64) -> Self {
		let mut slots = reader(slots.cast_mut());
		T::join(slots.read(), slots.read(), slots.read(), slots.read()).into()
	}
}

#[inline]
pub unsafe fn take<T: Ret>(slots: *const u64) -> T {
	T::take(slots)
}

pub struct Reader(*mut u64);

#[inline]
pub unsafe fn reader(slots: *mut u64) -> Reader {
	Reader(slots)
}

impl Reader {
	#[inline]
	pub fn read<T: Slot>(&mut self) -> T {
		unsafe {
			let bits = *self.0;
			self.0 = self.0.add(1);
			T::from_bits(bits)
		}
	}
}

/// What glue.js puts in slot 0. Arguments and results start at slot 1.
const RETURNED: u64 = 0;
const THREW: u64 = 1;
const PANICKED: u64 = 2;
/// An import with `catch` threw.
const CAUGHT_ERROR: u64 = 3;

/// Where the arguments of the functions below are, as calls to them may come between the writing and the
/// reading of the other slots.
const ARGUMENTS: usize = SLOTS - 8;

// Which function `Host::call` should run, if it isn't one from `FUNCTIONS`. The same as in glue.js.
const MALLOC: i32 = -2;
const FREE: i32 = -3;
const DESTROY_CLOSURE: i32 = -4;
const DESCRIBE_IMPORT: i32 = -5;
const DESCRIBE_EXPORTS: i32 = -6;
const PRINT: i32 = -7;

// What to tell glue.js to do, if not to call an import.
const START: i32 = -1;
// -2 and -3 are `COMPLETED` and `FAILED`.
const CLONE: i32 = -4;
const DROP: i32 = -5;
const STOP: i32 = -7;

type Function = unsafe fn(*mut u64);

/// The Rust functions that JavaScript has been told of, by number.
static FUNCTIONS: RwLock<Vec<Function>> = RwLock::new(Vec::new());

/// The number of a function.
pub fn function(function: Function) -> u32 {
	static KNOWN: Mutex<Option<HashMap<usize, u32>>> = Mutex::new(None);
	let mut known = KNOWN.lock().unwrap();
	*known
		.get_or_insert_with(HashMap::new)
		.entry(function as usize)
		.or_insert_with(|| {
			let mut functions = FUNCTIONS.write().unwrap();
			functions.push(function);
			functions.len() as u32 - 1
		})
}

/// The imports that have been called, by number.
static IMPORTS: RwLock<Vec<Imported>> = RwLock::new(Vec::new());

enum Imported {
	Named(&'static str),
	/// One that is described when it is called: its key is empty for a cast.
	Generic(Vec<u32>),
}

fn new_import(import: Imported) -> u32 {
	let mut imports = IMPORTS.write().unwrap();
	imports.push(import);
	imports.len() as u32 - 1
}

/// What a wasm import has become.
pub struct Import {
	symbol: &'static str,
	/// Its number, plus one.
	number: AtomicU32,
}

impl Import {
	pub const fn new(symbol: &'static str) -> Self {
		Import {
			symbol,
			number: AtomicU32::new(0),
		}
	}

	#[inline]
	pub unsafe fn call<R: Ret>(&self, arguments: &mut [u64]) -> R {
		R::take(call(self.number(), arguments))
	}

	fn number(&self) -> u32 {
		match self.number.load(Ordering::Relaxed) {
			0 => {
				// Should two threads both get here, one of the numbers is just never used again.
				let number = new_import(Imported::Named(self.symbol));
				self.number.store(number + 1, Ordering::Relaxed);
				number
			}
			number => number - 1,
		}
	}
}

/// Calls an import, and returns where its result is.
fn call(import: u32, arguments: &[u64]) -> *const u64 {
	let engine = current();
	assert!(arguments.len() < ARGUMENTS, "too many arguments");
	unsafe {
		std::ptr::copy_nonoverlapping(arguments.as_ptr(), engine.slots.add(1), arguments.len());
		engine.enter(import as i32);
		engine.slots.add(1)
	}
}

std::thread_local! {
	static DESCRIPTION: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

pub fn describe(word: u32) {
	DESCRIPTION.with(|description| description.borrow_mut().push(word));
}

fn described(describe: impl FnOnce()) -> Vec<u32> {
	let outer = DESCRIPTION.take();
	describe();
	DESCRIPTION.replace(outer)
}

/// Calls the import that has just been described. `function` tells which it is without the description.
pub unsafe fn generic_import(function: *const (), arguments: &mut [u64]) -> *const u64 {
	static KNOWN: RwLock<Option<HashMap<usize, u32>>> = RwLock::new(None);
	let known = KNOWN
		.read()
		.unwrap()
		.as_ref()
		.and_then(|known| known.get(&(function as usize)).copied());
	let number = DESCRIPTION.with(|description| {
		let mut description = description.borrow_mut();
		let number = known.unwrap_or_else(|| {
			let number = new_import(Imported::Generic(description.clone()));
			KNOWN
				.write()
				.unwrap()
				.get_or_insert_with(HashMap::new)
				.insert(function as usize, number);
			number
		});
		description.clear();
		number
	});
	call(number, arguments)
}

/// The JavaScript exception that an import with `catch` has caught.
pub struct Caught;

std::thread_local!(static CAUGHT: Cell<[u32; 2]> = const { Cell::new([0; 2]) });

impl Caught {
	pub fn get(&self) -> [u32; 2] {
		CAUGHT.get()
	}
	pub fn set(&self, value: [u32; 2]) {
		CAUGHT.set(value)
	}
}

/// A panic with this is a JavaScript exception on its way through Rust.
struct Thrown(u32);

impl Drop for Thrown {
	fn drop(&mut self) {
		drop(self.0);
	}
}

/// The first number of a `JsValue` is that of its engine, so that it's an error to use it in another.
const ENGINE_BITS: u32 = 24;

pub(crate) struct Shared {
	number: u32,
	slots: *mut u64,
	backend: Box<dyn Backend>,
	/// What the `static`s of `#[wasm_bindgen]` are in this engine.
	statics: RefCell<HashMap<usize, Box<dyn Any>>>,
	/// Panics on their way through JavaScript.
	panics: RefCell<Vec<Option<Box<dyn Any + Send>>>>,
	/// What Rust code that JavaScript calls gets as its `&Engine`. It isn't counted, as this owns it.
	lent: OnceCell<ManuallyDrop<Engine>>,
	/// How many of the calls to Rust that are running came from this engine.
	calls: Cell<u32>,
	pub(crate) tasks: crate::tied::Tasks,
}

std::thread_local! {
	static ENGINES: RefCell<[Option<Rc<Shared>>; 256]> = const { RefCell::new([const { None }; 256]) };
	static CURRENT: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
	/// The engine that called the Rust code that is running, if one did.
	static CALLER: Cell<u32> = const { Cell::new(0) };
}

fn current() -> Rc<Shared> {
	CURRENT
		.with(|current| current.borrow().clone())
		.expect("every function that needs an engine is given one")
}

/// Whether JavaScript is what called the Rust code that is running.
pub fn called() -> bool {
	CALLER.get() != 0
}

/// While this exists, its engine is the one that calls to JavaScript go to. `#[wasm_bindgen]` adds it to each
/// function that it makes, so that the code in there doesn't have to pass the engine on.
pub struct Using(Option<Rc<Shared>>);

impl Using {
	fn shared(engine: Rc<Shared>) -> Self {
		Using(CURRENT.with(|current| current.replace(Some(engine))))
	}
	#[inline]
	pub fn engine(engine: &Engine) -> Self {
		Using::shared(engine.0.clone())
	}
	/// Uses the engine that `value` is from.
	#[inline]
	pub fn value(value: &JsValue) -> Self {
		Using::shared(owner(value.idx).expect(GONE))
	}
}

impl Drop for Using {
	fn drop(&mut self) {
		CURRENT.with(|current| std::mem::swap(&mut *current.borrow_mut(), &mut self.0));
	}
}

impl JsValue {
	pub(crate) fn numbered(mut self) -> Self {
		self.idx = numbered(self.idx);
		self
	}
}

pub(crate) fn current_engine() -> Rc<Shared> {
	current()
}

impl Engine {
	pub(crate) fn of(value: u32) -> *const Shared {
		Rc::as_ptr(&owner(value).expect(GONE))
	}
	pub(crate) fn has(&self, value: u32) -> bool {
		value >> ENGINE_BITS == self.0.number
	}
	pub(crate) fn is_running(&self) -> bool {
		self.0.calls.get() != 0
	}
}

/// Polls a future with the engine in use that `using` says.
pub async fn with<F: std::future::Future>(using: impl Fn() -> Using, future: F) -> F::Output {
	let mut future = std::pin::pin!(future);
	std::future::poll_fn(|context| {
		let _using = using();
		future.as_mut().poll(context)
	})
	.await
}

/// Adds the engine's number to a value that came without it, which is one that doesn't have to be dropped.
pub fn numbered(value: u32) -> u32 {
	if value >> ENGINE_BITS == 0 {
		value | current().number << ENGINE_BITS
	} else {
		value
	}
}

/// The engine that a `JsValue` is from, if it still exists.
fn owner(value: u32) -> Option<Rc<Shared>> {
	ENGINES
		.try_with(|engines| engines.borrow()[(value >> ENGINE_BITS) as usize].clone())
		.ok()
		.flatten()
}

pub fn clone(value: u32) -> u32 {
	let engine = owner(value).expect(GONE);
	unsafe {
		*engine.slots.add(1) = value as u64;
		engine.enter(CLONE);
		*engine.slots.add(1) as u32
	}
}

const GONE: &str = "the JavaScript engine that this value is from has been dropped";

pub fn drop(value: u32) {
	let Some(engine) = owner(value) else { return };
	unsafe { *engine.slots.add(1) = value as u64 };
	engine.enter(DROP);
}

impl Shared {
	/// Has glue.js do something. If JavaScript threw, this panics.
	fn enter(self: &Rc<Self>, what: i32) {
		self.within(|| self.backend.enter(what));
	}

	fn within(self: &Rc<Self>, f: impl FnOnce() -> bool) {
		let using = Using::shared(self.clone());
		let worked = f();
		std::mem::drop(using);
		assert!(
			worked,
			"the JavaScript engine failed, perhaps because it ran out of stack"
		);
		unsafe {
			match *self.slots {
				RETURNED => {}
				CAUGHT_ERROR => Caught.set([1, *self.slots.add(1) as u32]),
				// On its way to JavaScript that this engine is running, which gets it.
				THREW if CALLER.get() == self.number => {
					resume_unwind(Box::new(Thrown(*self.slots.add(1) as u32)))
				}
				THREW => {
					let value = JsValue::_new(*self.slots.add(1) as u32);
					let _using = Using::shared(self.clone());
					let text = catch_unwind(AssertUnwindSafe(|| format!("{value:?}"))).unwrap_or_default();
					panic!("uncaught JavaScript exception: {text}")
				}
				PANICKED => {
					let number = *self.slots.add(1) as usize;
					resume_unwind(self.panics.borrow_mut()[number].take().unwrap())
				}
				_ => unreachable!(),
			}
		}
	}

	fn slot<T: Slot>(&self, index: usize) -> T {
		unsafe { T::from_bits(*self.slots.add(index)) }
	}

	fn set<T: Slot>(&self, index: usize, value: T) {
		unsafe { *self.slots.add(index) = value.to_bits() }
	}

	/// Leaves text for glue.js, which frees it.
	fn return_text(&self, text: String) {
		let text = text.into_bytes().into_boxed_slice();
		self.set(ARGUMENTS + 1, text.len());
		self.set(ARGUMENTS, Box::into_raw(text) as *mut u8 as usize);
	}
}

fn host_text(text: &[u8]) {
	let text = String::from_utf8_lossy(text).into_owned();
	current().return_text(text);
}

/// What JavaScript calls. A panic becomes a JavaScript exception, which `Shared::within` turns back into
/// that panic if nothing catches it.
fn host_call(function: i32) -> i32 {
	let engine = current();
	let caller = CALLER.replace(engine.number);
	engine.calls.set(engine.calls.get() + 1);
	let result = catch_unwind(AssertUnwindSafe(|| unsafe { run(&engine, function) }));
	engine.calls.set(engine.calls.get() - 1);
	CALLER.set(caller);
	let Err(panic) = result else {
		return RETURNED as i32;
	};
	match panic.downcast::<Thrown>() {
		Ok(thrown) => {
			engine.set(1, thrown.0);
			std::mem::forget(*thrown);
			THREW as i32
		}
		Err(panic) => {
			if let Some(value) = panic.downcast_ref::<JsValue>() {
				engine.set(1, crate::convert::IntoWasmAbi::into_abi(value.clone()));
				return THREW as i32;
			}
			let message = panic
				.downcast_ref::<&str>()
				.map(|text| text.to_string())
				.or_else(|| panic.downcast_ref::<String>().cloned())
				.unwrap_or_else(|| "No panic message available".to_string());
			let mut panics = engine.panics.borrow_mut();
			let number = panics.iter().position(Option::is_none).unwrap_or_else(|| {
				panics.push(None);
				panics.len() - 1
			});
			panics[number] = Some(panic);
			engine.return_text(message);
			engine.set(1, number as u32);
			PANICKED as i32
		}
	}
}

unsafe fn run(engine: &Shared, function: i32) {
	if function >= 0 {
		let function = FUNCTIONS.read().unwrap()[function as usize];
		return function(engine.slots.add(1));
	}
	let mut arguments = reader(engine.slots.add(ARGUMENTS));
	match function {
		MALLOC => {
			let pointer = __wbindgen_malloc(arguments.read(), arguments.read());
			engine.set(ARGUMENTS, pointer);
		}
		FREE => __wbindgen_free(arguments.read(), arguments.read(), arguments.read()),
		DESTROY_CLOSURE => crate::closure::__wbindgen_destroy_closure(arguments.read(), arguments.read()),
		DESCRIBE_IMPORT => {
			let number: u32 = arguments.read();
			let text = match &IMPORTS.read().unwrap()[number as usize] {
				Imported::Named(symbol) => registry::describe_import(symbol),
				Imported::Generic(description) => registry::describe_generic_import(description),
			};
			engine.return_text(text);
		}
		DESCRIBE_EXPORTS => engine.return_text(registry::describe_exports()),
		PRINT => {
			let (pointer, len): (WasmPtr<u8>, usize) = (arguments.read(), arguments.read());
			let text = std::slice::from_raw_parts(pointer.into_ptr(), len);
			std::println!("{}", String::from_utf8_lossy(text));
		}
		_ => unreachable!(),
	}
}

/// Links the engine whose feature this is called after, and declares its `start`.
macro_rules! engines {
	($($feature:literal $engine:ident;)*) => {
		$(#[cfg(feature = $feature)]
		mod $engine {
			extern crate std;
			use std::boxed::Box;
			anyengine_prefix::prefixed_engine!($engine);
		})*
	};
}

engines! {
	"v8_google_chrome" v8_google_chrome;
	"javascriptcore_apple_safari" javascriptcore_apple_safari;
	"spidermonkey_mozilla_firefox" spidermonkey_mozilla_firefox;
	"quickjs_bellard_embedded" quickjs_bellard_embedded;
	"quickjs_ng_embedded" quickjs_ng_embedded;
	"libjs_ladybird" libjs_ladybird;
}

/// A running JavaScript engine with its own global environment: the standard built-ins, `console`, and
/// `wasm_bindgen`, which has what this program exports with `#[wasm_bindgen]`.
///
/// There is one constructor per engine, and each exists only if its cargo feature is on. An `Engine` stays on
/// the thread that created it. Any number can exist at once, of any mix of kinds.
///
/// Everything from JavaScript that Rust holds borrows the engine, and so has to be dropped before it is:
///
/// ```compile_fail
/// let engine = Engine::v8();
/// let value = JsValue::from(&engine, 2);
/// drop(engine); // error: cannot move out of `engine` because it is borrowed
/// drop(value);
/// ```
pub struct Engine(pub(crate) Rc<Shared>);

impl Engine {
	/// Google's V8, from Chrome. Needs the feature `v8_google_chrome`.
	#[cfg(feature = "v8_google_chrome")]
	pub fn v8() -> Self {
		Self::start(v8_google_chrome::start)
	}

	/// Apple's JavaScriptCore, from Safari. Needs the feature `javascriptcore_apple_safari`.
	#[cfg(feature = "javascriptcore_apple_safari")]
	pub fn javascriptcore() -> Self {
		Self::start(javascriptcore_apple_safari::start)
	}

	/// Mozilla's SpiderMonkey, from Firefox. Needs the feature `spidermonkey_mozilla_firefox`.
	#[cfg(feature = "spidermonkey_mozilla_firefox")]
	pub fn spidermonkey() -> Self {
		Self::start(spidermonkey_mozilla_firefox::start)
	}

	/// Fabrice Bellard's QuickJS. Needs the feature `quickjs_bellard_embedded`.
	#[cfg(feature = "quickjs_bellard_embedded")]
	pub fn quickjs_bellard() -> Self {
		Self::start(quickjs_bellard_embedded::start)
	}

	/// QuickJS-ng, the community fork of QuickJS. Needs the feature `quickjs_ng_embedded`.
	#[cfg(feature = "quickjs_ng_embedded")]
	pub fn quickjs_ng() -> Self {
		Self::start(quickjs_ng_embedded::start)
	}

	/// Ladybird's LibJS. Needs the feature `libjs_ladybird`.
	#[cfg(feature = "libjs_ladybird")]
	pub fn libjs() -> Self {
		Self::start(libjs_ladybird::start)
	}

	fn start(start: Start) -> Self {
		let number = ENGINES
			.with(|engines| engines.borrow().iter().skip(1).position(Option::is_none))
			.expect("more than 255 JavaScript engines on one thread");
		let number = number as u32 + 1;
		let backend = start(
			include_str!("glue.js"),
			Host {
				call: host_call,
				text: host_text,
			},
		);
		let engine = Engine(Rc::new(Shared {
			number,
			slots: backend.slots(),
			backend,
			statics: Default::default(),
			panics: Default::default(),
			lent: OnceCell::new(),
			calls: Cell::new(0),
			tasks: Default::default(),
		}));
		let lent = ManuallyDrop::new(Engine(unsafe { std::ptr::read(&engine.0) }));
		let _ = engine.0.lent.set(lent);
		ENGINES.with(|engines| engines.borrow_mut()[number as usize] = Some(engine.0.clone()));
		engine.0.set(1, number);
		engine.0.enter(START);
		engine
	}

	/// The engine that runs this code.
	#[doc(hidden)]
	pub unsafe fn current<'a>() -> &'a Engine {
		Engine::lent(Rc::as_ptr(&current()))
	}

	/// This engine, for code that it runs, and so doesn't outlive it.
	pub(crate) unsafe fn lent<'a>(engine: *const Shared) -> &'a Engine {
		(*engine).lent.get().unwrap()
	}

	#[doc(hidden)]
	pub fn run_script(
		&self,
		source: &str,
		name: &str,
	) -> Result<crate::tied::JsValue<'_>, crate::tied::JsValue<'_>> {
		self.0.within(|| self.0.backend.run(source, name));
		let failed = self.0.slot::<u32>(2) != 0;
		let value = JsValue::_new(self.0.slot(1)).into();
		if failed {
			Err(value)
		} else {
			Ok(value)
		}
	}

	/// Runs the engine's promise jobs, unless it is in the middle of running JavaScript.
	pub(crate) fn run_promise_jobs(&self) {
		if self.0.calls.get() != 0 {
			return;
		}
		self.0.within(|| {
			self.0.backend.run_jobs();
			self.0.set(0, RETURNED);
			true
		});
	}
}

/// How glue.js knows a parameter that JavaScript doesn't see.
const ENGINE: u32 = 64;

impl WasmDescribe for Engine {
	fn describe() {
		inform(ENGINE);
	}
}

impl RefFromWasmAbi for Engine {
	type Abi = u32;
	type Anchor = &'static Engine;
	unsafe fn ref_from_abi(_: u32) -> Self::Anchor {
		Engine::current()
	}
}

/// The engine, as a parameter of an exported function.
pub type Lent = &'static Engine;

impl FromWasmAbi for &Engine {
	type Abi = u32;
	unsafe fn from_abi(_: u32) -> Self {
		Engine::current()
	}
}

impl Drop for Engine {
	fn drop(&mut self) {
		let stopped = catch_unwind(AssertUnwindSafe(|| {
			self.0.within(|| {
				// Dropping these can call JavaScript.
				self.0.tasks.clear();
				std::mem::drop(self.0.statics.take());
				self.0.set(0, RETURNED);
				true
			});
			self.0.enter(STOP);
		}));
		let _ = ENGINES.try_with(|engines| engines.borrow_mut()[self.0.number as usize].take());
		if let Err(panic) = stopped {
			if !std::thread::panicking() {
				resume_unwind(panic);
			}
		}
	}
}

/// A `static` with a value for each engine.
pub struct LazyCell<T, F = fn() -> T> {
	init: F,
	value: std::marker::PhantomData<fn() -> T>,
}

impl<T: 'static> LazyCell<T> {
	pub const fn new(init: fn() -> T) -> Self {
		LazyCell {
			init,
			value: std::marker::PhantomData,
		}
	}

	pub fn force(this: &Self) -> &T {
		let engine = current();
		let key = this as *const Self as usize;
		let known = |engine: &Shared| {
			let statics = engine.statics.borrow();
			statics
				.get(&key)
				.map(|value| value.downcast_ref::<T>().unwrap() as *const T)
		};
		let pointer = known(&engine).unwrap_or_else(|| {
			let value = Box::new((this.init)());
			engine.statics.borrow_mut().entry(key).or_insert(value);
			known(&engine).unwrap()
		});
		// It is in a box, which is only dropped with the engine.
		unsafe { &*pointer }
	}
}

impl<T: 'static> Deref for LazyCell<T> {
	type Target = T;
	fn deref(&self) -> &T {
		LazyCell::force(self)
	}
}
