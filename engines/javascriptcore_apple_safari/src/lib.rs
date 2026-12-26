//! JavaScriptCore, through the C API in the `rong_jscore_sys` crate.

use anyengine_backend::{Backend, Print};
use rong_jscore_sys::*;
use std::cell::Cell;
use std::ptr::{null, null_mut};

/// An owned `JSStringRef`.
struct Text(JSStringRef);

impl Text {
	fn new(text: &str) -> Self {
		let units: Vec<u16> = text.encode_utf16().collect();
		Text(unsafe { JSStringCreateWithCharacters(units.as_ptr(), units.len()) })
	}

	unsafe fn from_value(cx: JSContextRef, value: JSValueRef) -> Option<String> {
		unsafe {
			let text = Text(JSValueToStringCopy(cx, value, null_mut()));
			if text.0.is_null() {
				return None;
			}
			let len = JSStringGetLength(text.0);
			let units = if len == 0 {
				&[]
			} else {
				std::slice::from_raw_parts(JSStringGetCharactersPtr(text.0), len)
			};
			Some(String::from_utf16_lossy(units))
		}
	}
}

impl Drop for Text {
	fn drop(&mut self) {
		if !self.0.is_null() {
			unsafe { JSStringRelease(self.0) }
		}
	}
}

thread_local!(static PRINT: Cell<Option<Print>> = const { Cell::new(None) });

unsafe extern "C" fn print(
	cx: JSContextRef,
	_: JSObjectRef,
	_: JSObjectRef,
	argc: usize,
	argv: *const JSValueRef,
	_: *mut JSValueRef,
) -> JSValueRef {
	unsafe {
		if argc > 0
			&& let Some(text) = Text::from_value(cx, *argv)
			&& let Some(print) = PRINT.get()
		{
			print(text.as_ptr(), text.len());
		}
		JSValueMakeUndefined(cx)
	}
}

pub struct Selected {
	cx: JSGlobalContextRef,
	encode: JSObjectRef,
}

impl Selected {
	pub fn new(prelude: &str, print_fn: Print) -> Self {
		PRINT.set(Some(print_fn));
		unsafe {
			let cx = JSGlobalContextCreate(null_mut());
			let name = Text::new("__anyengine_print");
			let function = JSObjectMakeFunctionWithCallback(cx, name.0, Some(print));
			JSObjectSetProperty(cx, JSContextGetGlobalObject(cx), name.0, function, 0, null_mut());
			let encode = JSEvaluateScript(cx, Text::new(prelude).0, null_mut(), null_mut(), 1, null_mut());
			assert!(!encode.is_null(), "anyengine prelude failed");
			JSValueProtect(cx, encode);
			Selected {
				cx,
				encode: encode.cast_mut(),
			}
		}
	}
}

impl Backend for Selected {
	fn eval(&mut self, source: &str, name: &str) -> String {
		unsafe {
			let mut exception = null();
			// JavaScriptCore drains the microtask queue itself before this returns.
			let value = JSEvaluateScript(
				self.cx,
				Text::new(source).0,
				null_mut(),
				Text::new(name).0,
				1,
				&mut exception,
			);
			let failed = value.is_null();
			let args = [
				JSValueMakeBoolean(self.cx, failed),
				if failed { exception } else { value },
			];
			let text = JSObjectCallAsFunction(self.cx, self.encode, null_mut(), 2, args.as_ptr(), null_mut());
			if text.is_null() {
				None
			} else {
				Text::from_value(self.cx, text)
			}
			.unwrap_or_else(|| "eError\0\0could not describe the result".into())
		}
	}
}

impl Drop for Selected {
	fn drop(&mut self) {
		unsafe {
			JSValueUnprotect(self.cx, self.encode);
			JSGlobalContextRelease(self.cx);
		}
	}
}

#[unsafe(no_mangle)]
fn engine_start(prelude: &str, print: Print) -> Box<dyn Backend> {
	Box::new(Selected::new(prelude, print))
}
