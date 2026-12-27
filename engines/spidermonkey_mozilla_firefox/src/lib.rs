//! SpiderMonkey, through the `mozjs` crate.

use anyengine_backend::{Backend, COMPLETED, FAILED, Host, SLOTS};
use mozjs::context::{JSContext, RawJSContext};
use mozjs::gc::{RootedTraceableBox, ValueArray};
use mozjs::glue::{CreateJobQueue, DeleteJobQueue, JobQueueTraps, RustJobQueue};
use mozjs::jsapi::MutableHandleObject as RawObject;
use mozjs::jsapi::{CallArgs, HandleValueArray, Heap, JSObject, JSTracer, OnNewGlobalHookOption, Value};
use mozjs::jsapi::{GetArrayBufferByteLength, GetArrayBufferData, JS_ShutDown};
use mozjs::jsapi::{GetExecutionGlobalFromJSMicroTask, ToMaybeWrappedJSMicroTask};
use mozjs::jsval::{Int32Value, ObjectValue, StringValue, UndefinedValue};
use mozjs::realm::AutoRealm;
use mozjs::rooted;
use mozjs::rust::{CompileOptionsWrapper, HandleObject, HandleValue, MutableHandleValue};
use mozjs::rust::{JSEngine, JSEngineHandle, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS, ToString};
use mozjs::rust::{evaluate_script, wrappers2::*};
use std::cell::{Cell, RefCell};
use std::ffi::CString;
use std::ptr::{NonNull, copy_nonoverlapping, null, null_mut};
use std::rc::{Rc, Weak};
use std::slice;
use std::sync::OnceLock;

unsafe extern "C" {
	fn atexit(callback: unsafe extern "C" fn()) -> i32;
}

thread_local! {
	// SpiderMonkey allows one runtime per thread, so engines on a thread share it
	// and get a separate global each.
	static SHARED: RefCell<Weak<Shared>> = const { RefCell::new(Weak::new()) };
	static HOST: Cell<Option<Host>> = const { Cell::new(None) };
}

struct Shared {
	/// How to use the runtime while it is already in use, further up the stack.
	cx: NonNull<RawJSContext>,
	_runtime: Runtime,
	_queue: Queue, // declared second, so dropped after the runtime that uses it
}

/// SpiderMonkey stores pending promise jobs, but leaves running them to its host.
struct Queue(*mut RustJobQueue);

impl Drop for Queue {
	fn drop(&mut self) {
		unsafe { DeleteJobQueue(self.0) }
	}
}

const TRAPS: JobQueueTraps = {
	unsafe extern "C" fn no_data(_: *mut RawJSContext, a: RawObject, b: RawObject) -> bool {
		a.set(null_mut());
		b.set(null_mut());
		true
	}
	unsafe extern "C" fn no_global(_: *mut RawJSContext, global: RawObject) -> bool {
		global.set(null_mut());
		true
	}
	unsafe extern "C" fn run(cx: *mut RawJSContext) {
		unsafe { run_jobs(&mut JSContext::from_ptr(NonNull::new_unchecked(cx))) }
	}
	unsafe extern "C" fn nothing_to_trace(_: *mut JSTracer, _: *mut Value) {}
	JobQueueTraps {
		getHostDefinedData: Some(no_data),
		getHostDefinedGlobal: Some(no_global),
		runJobs: Some(run),
		traceNonGCThingMicroTask: Some(nothing_to_trace),
	}
};

unsafe fn run_jobs(cx: &mut JSContext) {
	unsafe {
		rooted!(&in(cx) let mut entry = UndefinedValue());
		rooted!(&in(cx) let mut job = null_mut::<JSObject>());
		rooted!(&in(cx) let mut global = null_mut::<JSObject>());
		while HasAnyMicroTasks(cx) {
			JS_DequeueNextMicroTask(cx, entry.handle_mut());
			job.set(ToMaybeWrappedJSMicroTask(&entry.get()));
			global.set(GetExecutionGlobalFromJSMicroTask(job.get()));
			if global.get().is_null() {
				continue;
			}
			let cx = &mut *AutoRealm::new_from_handle(cx, global.handle());
			if !RunJSMicroTask(cx, job.handle()) {
				JS_ClearPendingException(cx);
			}
		}
		ClearKeptObjects(cx);
	}
}

fn shared() -> Rc<Shared> {
	static ENGINE: OnceLock<JSEngineHandle> = OnceLock::new();
	let engine = ENGINE.get_or_init(|| {
		let engine = JSEngine::init().expect("SpiderMonkey failed to start");
		let handle = engine.handle();
		std::mem::forget(engine); // stays up for the life of the process
		// Without this, helper threads are still waiting on SpiderMonkey's global locks when
		// C++ destroys those, which aborts an otherwise successful process.
		unsafe extern "C" fn shut_down() {
			unsafe { JS_ShutDown() }
		}
		unsafe { atexit(shut_down) };
		handle
	});
	SHARED.with_borrow_mut(|shared| {
		shared.upgrade().unwrap_or_else(|| {
			let mut runtime = Runtime::new(engine.clone());
			let queue = unsafe { CreateJobQueue(&TRAPS) };
			unsafe { SetJobQueue(runtime.cx(), queue.cast()) };
			let cx = NonNull::new(unsafe { runtime.cx().raw_cx() }).unwrap();
			let new = Rc::new(Shared {
				cx,
				_runtime: runtime,
				_queue: Queue(queue),
			});
			*shared = Rc::downgrade(&new);
			new
		})
	})
}

fn host() -> Host {
	HOST.get().expect("the engine has started")
}

unsafe fn number(args: &CallArgs, index: u32) -> f64 {
	args.get(index).get().to_number()
}

/// The memory in the first two arguments.
unsafe fn memory<'a>(args: &CallArgs) -> &'a [u8] {
	unsafe {
		let (pointer, len) = (number(args, 0) as usize, number(args, 1) as usize);
		if len == 0 {
			&[]
		} else {
			slice::from_raw_parts(pointer as *const u8, len)
		}
	}
}

/// Defines functions with the parameters of a `JSNative`. They return `false` if they threw an exception.
macro_rules! functions {
	($(fn $name:ident($cx:ident, $args:ident) $body:block)*) => {$(
		unsafe extern "C" fn $name(cx: *mut RawJSContext, argc: u32, vp: *mut Value) -> bool {
			unsafe {
				let $cx = &mut JSContext::from_ptr(NonNull::new_unchecked(cx));
				let $args = CallArgs::from_vp(vp, argc);
				$body
			}
		}
	)*};
}

functions! {
	fn call(_cx, args) {
		args.rval().set(Int32Value((host().call)(number(&args, 0) as i32)));
		true
	}

	fn from_utf8(cx, args) {
		let text: Vec<u16> = String::from_utf8_lossy(memory(&args)).encode_utf16().collect();
		let text = JS_NewUCStringCopyN(cx, text.as_ptr(), text.len());
		if text.is_null() {
			return false;
		}
		args.rval().set(StringValue(&*text));
		true
	}

	fn to_utf8(cx, args) {
		let Some(text) = NonNull::new(ToString(cx, HandleValue::from_raw(args.get(0)))) else {
			return false;
		};
		(host().text)(mozjs::conversions::jsstr_to_string(cx, text).as_bytes());
		args.rval().set(UndefinedValue());
		true
	}

	fn read(cx, args) {
		let from = memory(&args);
		let buffer = NewArrayBuffer(cx, from.len());
		if buffer.is_null() {
			return false;
		}
		if !from.is_empty() {
			copy_nonoverlapping(from.as_ptr(), GetArrayBufferData(buffer, &mut false, null()), from.len());
		}
		args.rval().set(ObjectValue(buffer));
		true
	}

	fn write(_cx, args) {
		let buffer = args.get(1).get().to_object();
		let len = GetArrayBufferByteLength(buffer);
		if len != 0 {
			copy_nonoverlapping(
				GetArrayBufferData(buffer, &mut false, null()),
				number(&args, 0) as usize as *mut u8,
				len,
			);
		}
		args.rval().set(UndefinedValue());
		true
	}

	fn view(cx, args) {
		let of = memory(&args);
		let buffer = NewArrayBufferWithUserOwnedContents(cx, of.len(), of.as_ptr().cast_mut().cast());
		if buffer.is_null() {
			return false;
		}
		args.rval().set(ObjectValue(buffer));
		true
	}
}

fn run(
	cx: &mut JSContext,
	global: HandleObject,
	source: &str,
	name: &str,
	value: MutableHandleValue,
) -> bool {
	let name = CString::new(name.replace('\0', "")).unwrap();
	let options = CompileOptionsWrapper::new(cx, name, 1);
	evaluate_script(cx, global, source, value, options).is_ok()
}

type Root = RootedTraceableBox<Heap<*mut JSObject>>;

pub struct Selected {
	// Declared first, so dropped before the runtime they belong to.
	global: Root,
	enter: Root,
	_buffer: Root,
	shared: Rc<Shared>,
	/// The memory of `buffer`, which SpiderMonkey could move if it were its own.
	slots: *mut [u64; SLOTS],
}

impl Selected {
	pub fn new(glue: &str, host: Host) -> Self {
		HOST.set(Some(host));
		let shared = shared();
		let cx = &mut unsafe { JSContext::from_ptr(shared.cx) };
		let slots = Box::into_raw(Box::new([0u64; SLOTS]));
		unsafe {
			let mut options = RealmOptions::default();
			options.creationOptions_.sharedMemoryAndAtomics_ = true;
			options.behaviors_.clampAndJitterTime_ = false;
			let hook = OnNewGlobalHookOption::FireOnNewGlobalHook;
			rooted!(&in(cx) let global = JS_NewGlobalObject(cx, &SIMPLE_GLOBAL_CLASS, null_mut(), hook, &*options));
			let mut realm = AutoRealm::new_from_handle(cx, global.handle());
			let (handle, cx) = realm.global_and_reborrow();
			rooted!(&in(cx) let mut args = vec![UndefinedValue(); 7]);
			let functions = [
				(c"call", call as unsafe extern "C" fn(_, _, _) -> _),
				(c"fromUtf8", from_utf8),
				(c"toUtf8", to_utf8),
				(c"read", read),
				(c"write", write),
				(c"view", view),
			];
			for (i, (name, function)) in functions.into_iter().enumerate() {
				let function = JS_NewFunction(cx, Some(function), 2, 0, name.as_ptr());
				args.set_index(i, ObjectValue(mozjs::jsapi::JS_GetFunctionObject(function)));
			}
			rooted!(&in(cx) let buffer = NewArrayBufferWithUserOwnedContents(cx, SLOTS * 8, slots.cast()));
			args.set_index(6, ObjectValue(buffer.get()));
			rooted!(&in(cx) let mut glue_ = UndefinedValue());
			assert!(
				run(cx, handle, glue, "anyengine", glue_.handle_mut()),
				"anyengine's glue failed"
			);
			rooted!(&in(cx) let mut enter = UndefinedValue());
			let args = HandleValueArray::from(&args);
			let worked = JS_CallFunctionValue(cx, handle, glue_.handle(), &args, enter.handle_mut());
			assert!(worked, "anyengine's glue failed");
			let root = |object| RootedTraceableBox::from_box(Heap::boxed(object));
			let (global, enter, _buffer) = (root(global.get()), root(enter.to_object()), root(buffer.get()));
			std::mem::drop(realm);
			Selected {
				global,
				enter,
				_buffer,
				shared,
				slots,
			}
		}
	}

	unsafe fn enter_with(
		&self,
		cx: &mut JSContext,
		global: HandleObject,
		function: i32,
		value: Value,
	) -> bool {
		unsafe {
			rooted!(&in(cx) let args = ValueArray::new([Int32Value(function), value]));
			rooted!(&in(cx) let enter = ObjectValue(self.enter.get()));
			rooted!(&in(cx) let mut result = UndefinedValue());
			let args = HandleValueArray::from(&args);
			let worked = JS_CallFunctionValue(cx, global, enter.handle(), &args, result.handle_mut());
			if !worked {
				JS_ClearPendingException(cx);
			}
			worked
		}
	}
}

impl Backend for Selected {
	fn slots(&self) -> *mut u64 {
		self.slots.cast()
	}

	fn enter(&self, function: i32) -> bool {
		unsafe {
			let cx = &mut JSContext::from_ptr(self.shared.cx);
			let mut realm = AutoRealm::new_from_handle(cx, self.global.handle());
			let (global, cx) = realm.global_and_reborrow();
			self.enter_with(cx, global, function, UndefinedValue())
		}
	}

	fn run(&self, source: &str, name: &str) -> bool {
		unsafe {
			let cx = &mut JSContext::from_ptr(self.shared.cx);
			let mut realm = AutoRealm::new_from_handle(cx, self.global.handle());
			let (global, cx) = realm.global_and_reborrow();
			rooted!(&in(cx) let mut value = UndefinedValue());
			let failed = !run(cx, global, source, name, value.handle_mut());
			if failed {
				JS_GetPendingException(cx, value.handle_mut());
				JS_ClearPendingException(cx);
			}
			self.enter_with(cx, global, if failed { FAILED } else { COMPLETED }, value.get())
		}
	}

	fn run_jobs(&self) {
		unsafe { run_jobs(&mut JSContext::from_ptr(self.shared.cx)) }
	}
}

#[unsafe(no_mangle)]
fn engine_start(glue: &str, host: Host) -> Box<dyn Backend> {
	Box::new(Selected::new(glue, host))
}
