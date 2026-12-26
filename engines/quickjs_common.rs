// Included by both QuickJS engines, which each name their C API `js`. It is the
// same for everything needed here.

use anyengine_backend::{Backend, Print};
use std::ffi::{CString, c_int};
use std::ptr::null_mut;

unsafe fn to_string(cx: *mut js::JSContext, value: js::JSValue) -> Option<String> {
	unsafe {
		let mut len = 0;
		let text = js::JS_ToCStringLen(cx, &mut len, value);
		if text.is_null() {
			js::JS_FreeValue(cx, js::JS_GetException(cx));
			return None;
		}
		let owned = String::from_utf8_lossy(std::slice::from_raw_parts(text.cast(), len)).into_owned();
		js::JS_FreeCString(cx, text);
		Some(owned)
	}
}

thread_local!(static PRINT: std::cell::Cell<Option<Print>> = const { std::cell::Cell::new(None) });

unsafe extern "C" fn print(
	cx: *mut js::JSContext,
	_: js::JSValue,
	argc: c_int,
	argv: *mut js::JSValue,
) -> js::JSValue {
	unsafe {
		if argc > 0
			&& let Some(text) = to_string(cx, *argv)
			&& let Some(print) = PRINT.get()
		{
			print(text.as_ptr(), text.len());
		}
	}
	js::JS_UNDEFINED
}

pub struct Selected {
	rt: *mut js::JSRuntime,
	cx: *mut js::JSContext,
	encode: js::JSValue,
}

impl Selected {
	unsafe fn run(cx: *mut js::JSContext, source: &str, name: &str) -> js::JSValue {
		// JS_Eval takes a length but also requires a terminating NUL.
		let mut text = Vec::with_capacity(source.len() + 1);
		text.extend_from_slice(source.as_bytes());
		text.push(0);
		let name = CString::new(name.replace('\0', "")).unwrap();
		unsafe { js::JS_Eval(cx, text.as_ptr().cast(), source.len() as _, name.as_ptr(), 0) }
	}
}

impl Selected {
	pub fn new(prelude: &str, print_fn: Print) -> Self {
		PRINT.set(Some(print_fn));
		unsafe {
			let rt = js::JS_NewRuntime();
			let cx = js::JS_NewContext(rt);
			assert!(!cx.is_null(), "out of memory");
			let name = c"__anyengine_print".as_ptr();
			let global = js::JS_GetGlobalObject(cx);
			let function =
				js::JS_NewCFunction2(cx, Some(print), name, 1, js::JSCFunctionEnum_JS_CFUNC_generic, 0);
			js::JS_SetPropertyStr(cx, global, name, function);
			js::JS_FreeValue(cx, global);
			let encode = Self::run(cx, prelude, "anyengine");
			assert!(!js::JS_IsException(encode), "anyengine prelude failed");
			Selected { rt, cx, encode }
		}
	}
}

impl Backend for Selected {
	fn eval(&mut self, source: &str, name: &str) -> String {
		unsafe {
			let value = Self::run(self.cx, source, name);
			let failed = js::JS_IsException(value);
			let value = if failed {
				js::JS_GetException(self.cx)
			} else {
				value
			};

			let mut job_cx = null_mut();
			loop {
				match js::JS_ExecutePendingJob(self.rt, &mut job_cx) {
					0 => break,
					n if n < 0 => js::JS_FreeValue(job_cx, js::JS_GetException(job_cx)),
					_ => {}
				}
			}

			let text = {
				let mut args = [if failed { js::JS_TRUE } else { js::JS_FALSE }, value];
				let text = js::JS_Call(self.cx, self.encode, js::JS_UNDEFINED, 2, args.as_mut_ptr());
				let owned = if js::JS_IsException(text) {
					js::JS_FreeValue(self.cx, js::JS_GetException(self.cx));
					None
				} else {
					to_string(self.cx, text)
				};
				js::JS_FreeValue(self.cx, text);
				owned.unwrap_or_else(|| "eError\0\0could not describe the result".into())
			};
			js::JS_FreeValue(self.cx, value);
			text
		}
	}
}

impl Drop for Selected {
	fn drop(&mut self) {
		unsafe {
			js::JS_FreeValue(self.cx, self.encode);
			js::JS_FreeContext(self.cx);
			js::JS_FreeRuntime(self.rt);
		}
	}
}

#[unsafe(no_mangle)]
fn engine_start(prelude: &str, print: Print) -> Box<dyn Backend> {
	Box::new(Selected::new(prelude, print))
}
