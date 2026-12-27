// Included by both QuickJS engines, which each name their C API `js`. It is the
// same for everything needed here.

use anyengine_backend::{Backend, COMPLETED, FAILED, Host, SLOTS};
use std::cell::Cell;
use std::ffi::{CStr, CString, c_int};
use std::ptr::{copy_nonoverlapping, null_mut};
use std::slice;

thread_local!(static HOST: Cell<Option<Host>> = const { Cell::new(None) });

fn host() -> Host {
	HOST.get().expect("the engine has started")
}

type Args = *mut js::JSValue;

unsafe fn number(cx: *mut js::JSContext, args: Args, index: usize) -> f64 {
	let mut number = 0.0;
	unsafe { js::JS_ToFloat64(cx, &mut number, *args.add(index)) };
	number
}

unsafe extern "C" fn call(cx: *mut js::JSContext, _: js::JSValue, _: c_int, args: Args) -> js::JSValue {
	unsafe { js::JS_MKVAL(js::JS_TAG_INT, (host().call)(number(cx, args, 0) as i32)) }
}

unsafe extern "C" fn from_utf8(cx: *mut js::JSContext, _: js::JSValue, _: c_int, args: Args) -> js::JSValue {
	unsafe {
		let (pointer, len) = (number(cx, args, 0) as usize, number(cx, args, 1) as usize);
		if len == 0 {
			return js::JS_NewStringLen(cx, c"".as_ptr(), 0);
		}
		// QuickJS has its own idea of what to do with invalid text.
		let text = String::from_utf8_lossy(slice::from_raw_parts(pointer as *const u8, len));
		js::JS_NewStringLen(cx, text.as_ptr().cast(), text.len() as _)
	}
}

unsafe extern "C" fn to_utf8(cx: *mut js::JSContext, _: js::JSValue, _: c_int, args: Args) -> js::JSValue {
	unsafe {
		let mut len = 0;
		let text = js::JS_ToCStringLen(cx, &mut len, *args);
		if text.is_null() {
			return js::JS_EXCEPTION;
		}
		(host().text)(slice::from_raw_parts(text.cast(), len as usize));
		js::JS_FreeCString(cx, text);
	}
	js::JS_UNDEFINED
}

unsafe extern "C" fn read(cx: *mut js::JSContext, _: js::JSValue, _: c_int, args: Args) -> js::JSValue {
	unsafe {
		let (pointer, len) = (number(cx, args, 0) as usize, number(cx, args, 1) as usize);
		// It wants a pointer even if there is nothing to copy.
		let pointer = if len == 0 { c"".as_ptr().cast() } else { pointer as *const u8 };
		js::JS_NewArrayBufferCopy(cx, pointer, len as _)
	}
}

unsafe extern "C" fn write(cx: *mut js::JSContext, _: js::JSValue, _: c_int, args: Args) -> js::JSValue {
	unsafe {
		let mut len = 0;
		let data = js::JS_GetArrayBuffer(cx, &mut len, *args.add(1));
		if data.is_null() {
			return js::JS_EXCEPTION;
		}
		copy_nonoverlapping(data, number(cx, args, 0) as usize as *mut u8, len as usize);
	}
	js::JS_UNDEFINED
}

unsafe extern "C" fn view(cx: *mut js::JSContext, _: js::JSValue, _: c_int, args: Args) -> js::JSValue {
	unsafe { view_buffer(cx, number(cx, args, 0) as usize as *mut u8, number(cx, args, 1) as _) }
}

pub struct Selected {
	rt: *mut js::JSRuntime,
	cx: *mut js::JSContext,
	enter: js::JSValue,
	slots: *mut u64,
}

impl Selected {
	unsafe fn eval(cx: *mut js::JSContext, source: &str, name: &str) -> js::JSValue {
		// JS_Eval takes a length but also requires a terminating NUL.
		let mut text = Vec::with_capacity(source.len() + 1);
		text.extend_from_slice(source.as_bytes());
		text.push(0);
		let name = CString::new(name.replace('\0', "")).unwrap();
		unsafe { js::JS_Eval(cx, text.as_ptr().cast(), source.len() as _, name.as_ptr(), 0) }
	}

	pub fn new(glue: &str, host: Host) -> Self {
		HOST.set(Some(host));
		unsafe {
			let rt = js::JS_NewRuntime();
			let cx = js::JS_NewContext(rt);
			assert!(!cx.is_null(), "out of memory");
			let function = |name: &CStr, function, parameters| {
				let kind = js::JSCFunctionEnum_JS_CFUNC_generic;
				js::JS_NewCFunction2(cx, Some(function), name.as_ptr(), parameters, kind, 0)
			};
			let zeros = [0u64; SLOTS];
			let mut args = [
				function(c"call", call, 1),
				function(c"fromUtf8", from_utf8, 2),
				function(c"toUtf8", to_utf8, 1),
				function(c"read", read, 2),
				function(c"write", write, 2),
				function(c"view", view, 2),
				js::JS_NewArrayBufferCopy(cx, zeros.as_ptr().cast(), size_of_val(&zeros) as _),
			];
			let slots = js::JS_GetArrayBuffer(cx, &mut 0, args[6]).cast();
			let glue = Self::eval(cx, glue, "anyengine");
			let enter = js::JS_Call(cx, glue, js::JS_UNDEFINED, args.len() as _, args.as_mut_ptr());
			if js::JS_IsException(enter) {
				let mut len = 0;
				let text = js::JS_ToCStringLen(cx, &mut len, js::JS_GetException(cx));
				panic!("anyengine's glue failed: {:?}", CStr::from_ptr(text));
			}
			js::JS_FreeValue(cx, glue);
			args.into_iter().for_each(|value| js::JS_FreeValue(cx, value));
			Selected { rt, cx, enter, slots }
		}
	}

	fn enter_with(&self, function: i32, value: js::JSValue) -> bool {
		unsafe {
			let mut args = [js::JS_MKVAL(js::JS_TAG_INT, function), value];
			let result = js::JS_Call(self.cx, self.enter, js::JS_UNDEFINED, 2, args.as_mut_ptr());
			let failed = js::JS_IsException(result);
			js::JS_FreeValue(self.cx, if failed { js::JS_GetException(self.cx) } else { result });
			!failed
		}
	}
}

impl Backend for Selected {
	fn slots(&self) -> *mut u64 {
		self.slots
	}

	fn enter(&self, function: i32) -> bool {
		self.enter_with(function, js::JS_UNDEFINED)
	}

	fn run(&self, source: &str, name: &str) -> bool {
		unsafe {
			let value = Self::eval(self.cx, source, name);
			let failed = js::JS_IsException(value);
			let value = if failed { js::JS_GetException(self.cx) } else { value };
			let worked = self.enter_with(if failed { FAILED } else { COMPLETED }, value);
			js::JS_FreeValue(self.cx, value);
			worked
		}
	}

	fn run_jobs(&self) {
		let mut cx = null_mut();
		unsafe {
			loop {
				match js::JS_ExecutePendingJob(self.rt, &mut cx) {
					0 => break,
					n if n < 0 => js::JS_FreeValue(cx, js::JS_GetException(cx)),
					_ => {}
				}
			}
		}
	}
}

impl Drop for Selected {
	fn drop(&mut self) {
		unsafe {
			js::JS_FreeValue(self.cx, self.enter);
			js::JS_FreeContext(self.cx);
			js::JS_FreeRuntime(self.rt);
		}
	}
}

#[unsafe(no_mangle)]
fn engine_start(glue: &str, host: Host) -> Box<dyn Backend> {
	Box::new(Selected::new(glue, host))
}
