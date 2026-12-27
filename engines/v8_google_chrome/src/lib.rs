//! V8, through the `v8` crate.

use anyengine_backend::{Backend, COMPLETED, FAILED, Host, SLOTS};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::{copy_nonoverlapping, null_mut};
use std::rc::{Rc, Weak};
use std::slice;
use std::sync::OnceLock;

thread_local! {
	// V8 requires isolates to be dropped in reverse order of creation, so engines on
	// a thread share one isolate and get a separate context each.
	static ISOLATE: RefCell<Weak<Isolate>> = const { RefCell::new(Weak::new()) };
	static HOST: Cell<Option<Host>> = const { Cell::new(None) };
}

struct Isolate {
	/// How to use it while it is already in use, further up the stack.
	pointer: v8::UnsafeRawIsolatePtr,
	_owned: v8::OwnedIsolate,
}

fn platform() -> &'static v8::SharedRef<v8::Platform> {
	static PLATFORM: OnceLock<v8::SharedRef<v8::Platform>> = OnceLock::new();
	PLATFORM.get_or_init(|| {
		let platform = v8::new_default_platform(0, false).make_shared();
		v8::V8::initialize_platform(platform.clone());
		v8::V8::initialize();
		platform
	})
}

fn isolate() -> Rc<Isolate> {
	platform();
	ISOLATE.with_borrow_mut(|shared| {
		shared.upgrade().unwrap_or_else(|| {
			let mut owned = v8::Isolate::new(Default::default());
			owned.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
			let pointer = unsafe { owned.as_raw_isolate_ptr() };
			let isolate = Rc::new(Isolate {
				pointer,
				_owned: owned,
			});
			*shared = Rc::downgrade(&isolate);
			isolate
		})
	})
}

fn host() -> Host {
	HOST.get().expect("the engine has started")
}

fn number(s: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, index: i32) -> f64 {
	args.get(index).number_value(s).unwrap_or(0.0)
}

/// The memory in the arguments `index` and `index + 1`.
unsafe fn memory<'a>(s: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, index: i32) -> &'a [u8] {
	let (pointer, len) = (
		number(s, args, index) as usize,
		number(s, args, index + 1) as usize,
	);
	if len == 0 {
		&[]
	} else {
		unsafe { slice::from_raw_parts(pointer as *const u8, len) }
	}
}

fn call(s: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut result: v8::ReturnValue) {
	result.set_int32((host().call)(number(s, &args, 0) as i32));
}

fn from_utf8(s: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut result: v8::ReturnValue) {
	let text = unsafe { memory(s, &args, 0) };
	// If this is `None`, the text is too long, and V8 has thrown an exception.
	if let Some(text) = v8::String::new_from_utf8(s, text, v8::NewStringType::Normal) {
		result.set(text.into());
	}
}

fn to_utf8(s: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
	(host().text)(args.get(0).to_rust_string_lossy(s).as_bytes());
}

fn read(s: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut result: v8::ReturnValue) {
	let from = unsafe { memory(s, &args, 0) };
	let buffer = v8::ArrayBuffer::new(s, from.len());
	if let Some(data) = buffer.data() {
		unsafe { copy_nonoverlapping(from.as_ptr(), data.as_ptr().cast(), from.len()) };
	}
	result.set(buffer.into());
}

fn write(s: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
	let to = number(s, &args, 0) as usize as *mut u8;
	let buffer = args.get(1).cast::<v8::ArrayBuffer>();
	if let Some(data) = buffer.data() {
		unsafe { copy_nonoverlapping(data.as_ptr().cast(), to, buffer.byte_length()) };
	}
}

fn view(s: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut result: v8::ReturnValue) {
	unsafe extern "C" fn keep(_: *mut c_void, _: usize, _: *mut c_void) {}
	let of = unsafe { memory(s, &args, 0) };
	let store = unsafe {
		v8::ArrayBuffer::new_backing_store_from_ptr(of.as_ptr().cast_mut().cast(), of.len(), keep, null_mut())
	};
	result.set(v8::ArrayBuffer::with_backing_store(s, &store.make_shared()).into());
}

pub struct Selected {
	// Declared first, so dropped before the isolate they belong to.
	context: v8::Global<v8::Context>,
	enter: v8::Global<v8::Function>,
	_buffer: v8::Global<v8::ArrayBuffer>,
	slots: *mut u64,
	isolate: Rc<Isolate>,
}

impl Selected {
	pub fn new(glue: &str, host: Host) -> Self {
		HOST.set(Some(host));
		let shared = isolate();
		let mut isolate = unsafe { v8::Isolate::from_raw_isolate_ptr(shared.pointer) };
		let (context, enter, buffer, slots) = {
			v8::scope!(let hs, &mut isolate);
			let cx = v8::Context::new(hs, Default::default());
			let s = &mut v8::ContextScope::new(hs, cx);
			let buffer = v8::ArrayBuffer::new(s, SLOTS * 8);
			let args = [
				v8::Function::new(s, call).unwrap().into(),
				v8::Function::new(s, from_utf8).unwrap().into(),
				v8::Function::new(s, to_utf8).unwrap().into(),
				v8::Function::new(s, read).unwrap().into(),
				v8::Function::new(s, write).unwrap().into(),
				v8::Function::new(s, view).unwrap().into(),
				buffer.into(),
			];
			let source = v8::String::new(s, glue).unwrap();
			let glue = v8::Script::compile(s, source, None).and_then(|script| script.run(s));
			let glue: v8::Local<v8::Function> = glue.expect("anyengine's glue failed").try_into().unwrap();
			let this = v8::undefined(s).into();
			let enter = glue.call(s, this, &args).expect("anyengine's glue failed");
			let enter: v8::Local<v8::Function> = enter.try_into().unwrap();
			(
				v8::Global::new(s, cx),
				v8::Global::new(s, enter),
				v8::Global::new(s, buffer),
				buffer.data().unwrap().as_ptr().cast(),
			)
		};
		Selected {
			context,
			enter,
			_buffer: buffer,
			slots,
			isolate: shared,
		}
	}

	fn enter_with(&self, s: &mut v8::PinScope, function: i32, value: v8::Local<v8::Value>) -> bool {
		let args = [v8::Integer::new(s, function).into(), value];
		let this = v8::undefined(s).into();
		v8::Local::new(s, &self.enter).call(s, this, &args).is_some()
	}
}

/// Opens the scopes that everything in V8 needs.
macro_rules! enter {
	($self:ident, $s:ident) => {
		let mut isolate = unsafe { v8::Isolate::from_raw_isolate_ptr($self.isolate.pointer) };
		v8::scope!(let hs, &mut isolate);
		let cx = v8::Local::new(hs, &$self.context);
		let $s = &mut v8::ContextScope::new(hs, cx);
		v8::tc_scope!(let $s, $s);
	};
}

impl Backend for Selected {
	fn slots(&self) -> *mut u64 {
		self.slots
	}

	fn enter(&self, function: i32) -> bool {
		enter!(self, s);
		let nothing = v8::undefined(s).into();
		self.enter_with(s, function, nothing)
	}

	fn run(&self, source: &str, name: &str) -> bool {
		enter!(self, s);
		let name = v8::String::new(s, name).unwrap();
		let origin = v8::ScriptOrigin::new(s, name.into(), 0, 0, false, 0, None, false, false, false, None);
		let value = v8::String::new(s, source)
			.and_then(|source| v8::Script::compile(s, source, Some(&origin)))
			.and_then(|script| script.run(s));
		let result = if value.is_some() { COMPLETED } else { FAILED };
		let value = value
			.or_else(|| s.exception())
			.unwrap_or_else(|| v8::undefined(s).into());
		s.reset();
		self.enter_with(s, result, value)
	}

	fn run_jobs(&self) {
		enter!(self, s);
		s.perform_microtask_checkpoint();
		// V8's own tasks, such as the callbacks of a `FinalizationRegistry`.
		while v8::Platform::pump_message_loop(platform(), s, false) {
			s.perform_microtask_checkpoint();
		}
	}
}

#[unsafe(no_mangle)]
fn engine_start(glue: &str, host: Host) -> Box<dyn Backend> {
	Box::new(Selected::new(glue, host))
}
