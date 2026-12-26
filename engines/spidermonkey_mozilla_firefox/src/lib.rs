//! SpiderMonkey, through the `mozjs` crate.

use anyengine_backend::{Backend, Print};
use mozjs::context::{JSContext, RawJSContext};
use mozjs::gc::{RootedTraceableBox, ValueArray};
use mozjs::glue::{CreateJobQueue, DeleteJobQueue, JobQueueTraps, RustJobQueue};
use mozjs::jsapi::{CallArgs, HandleValueArray, Heap, JSObject, JSTracer, OnNewGlobalHookOption, Value};
use mozjs::jsapi::{GetExecutionGlobalFromJSMicroTask, ToMaybeWrappedJSMicroTask};
use mozjs::jsapi::{JS_ShutDown, MutableHandleObject as RawObject};
use mozjs::jsval::{BooleanValue, ObjectValue, UndefinedValue};
use mozjs::realm::AutoRealm;
use mozjs::rooted;
use mozjs::rust::{CompileOptionsWrapper, HandleObject, HandleValue, MutableHandleValue};
use mozjs::rust::{JSEngine, JSEngineHandle, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS, ToString};
use mozjs::rust::{evaluate_script, wrappers2::*};
use std::cell::{Cell, RefCell};
use std::ffi::CString;
use std::ptr::{NonNull, null_mut};
use std::rc::{Rc, Weak};
use std::sync::OnceLock;

unsafe extern "C" {
	fn atexit(callback: unsafe extern "C" fn()) -> i32;
}

thread_local! {
	// SpiderMonkey allows one runtime per thread, so engines on a thread share it
	// and get a separate global each.
	static HOST: RefCell<Weak<RefCell<Host>>> = const { RefCell::new(Weak::new()) };
	static PRINT: Cell<Option<Print>> = const { Cell::new(None) };
}

struct Host {
	runtime: Runtime,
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

fn host() -> Rc<RefCell<Host>> {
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
	HOST.with_borrow_mut(|shared| {
		shared.upgrade().unwrap_or_else(|| {
			let mut runtime = Runtime::new(engine.clone());
			let queue = unsafe { CreateJobQueue(&TRAPS) };
			unsafe { SetJobQueue(runtime.cx(), queue.cast()) };
			let host = Rc::new(RefCell::new(Host {
				runtime,
				_queue: Queue(queue),
			}));
			*shared = Rc::downgrade(&host);
			host
		})
	})
}

unsafe fn to_string(cx: &mut JSContext, value: HandleValue) -> Option<String> {
	unsafe {
		let text = NonNull::new(ToString(cx, value));
		if text.is_none() {
			JS_ClearPendingException(cx);
		}
		text.map(|text| mozjs::conversions::jsstr_to_string(cx, text))
	}
}

unsafe extern "C" fn print(cx: *mut RawJSContext, argc: u32, vp: *mut Value) -> bool {
	unsafe {
		let mut cx = JSContext::from_ptr(NonNull::new_unchecked(cx));
		let args = CallArgs::from_vp(vp, argc);
		if argc > 0
			&& let Some(text) = to_string(&mut cx, HandleValue::from_raw(args.get(0)))
			&& let Some(print) = PRINT.get()
		{
			print(text.as_ptr(), text.len());
		}
		args.rval().set(UndefinedValue());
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
	encode: Root,
	host: Rc<RefCell<Host>>,
}

impl Selected {
	pub fn new(prelude: &str, print_fn: Print) -> Self {
		PRINT.set(Some(print_fn));
		let shared = host();
		let mut host = shared.borrow_mut();
		let cx = host.runtime.cx();
		let (global, encode) = unsafe {
			let mut options = RealmOptions::default();
			options.creationOptions_.sharedMemoryAndAtomics_ = true;
			options.behaviors_.clampAndJitterTime_ = false;
			let hook = OnNewGlobalHookOption::FireOnNewGlobalHook;
			rooted!(&in(cx) let global = JS_NewGlobalObject(cx, &SIMPLE_GLOBAL_CLASS, null_mut(), hook, &*options));
			let mut realm = AutoRealm::new_from_handle(cx, global.handle());
			let (handle, cx) = realm.global_and_reborrow();
			JS_DefineFunction(cx, handle, c"__anyengine_print".as_ptr(), Some(print), 1, 0);
			rooted!(&in(cx) let mut encode = UndefinedValue());
			assert!(
				run(cx, handle, prelude, "anyengine", encode.handle_mut()),
				"anyengine prelude failed"
			);
			(
				RootedTraceableBox::from_box(Heap::boxed(global.get())),
				RootedTraceableBox::from_box(Heap::boxed(encode.to_object())),
			)
		};
		drop(host);
		Selected {
			global,
			encode,
			host: shared,
		}
	}
}

impl Backend for Selected {
	fn eval(&mut self, source: &str, name: &str) -> String {
		let mut host = self.host.borrow_mut();
		let cx = host.runtime.cx();
		unsafe {
			let mut realm = AutoRealm::new_from_handle(cx, self.global.handle());
			let (global, cx) = realm.global_and_reborrow();
			rooted!(&in(cx) let mut value = UndefinedValue());
			let failed = !run(cx, global, source, name, value.handle_mut());
			if failed {
				JS_GetPendingException(cx, value.handle_mut());
				JS_ClearPendingException(cx);
			}
			run_jobs(cx);
			rooted!(&in(cx) let args = ValueArray::new([BooleanValue(failed), value.get()]));
			rooted!(&in(cx) let encode = ObjectValue(self.encode.get()));
			rooted!(&in(cx) let mut text = UndefinedValue());
			let args = HandleValueArray::from(&args);
			if JS_CallFunctionValue(cx, global, encode.handle(), &args, text.handle_mut()) {
				if let Some(text) = to_string(cx, text.handle()) {
					return text;
				}
			}
			JS_ClearPendingException(cx);
			"eError\0\0could not describe the result".into()
		}
	}
}

#[unsafe(no_mangle)]
fn engine_start(prelude: &str, print: Print) -> Box<dyn Backend> {
	Box::new(Selected::new(prelude, print))
}
