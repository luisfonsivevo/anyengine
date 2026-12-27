//! JavaScriptCore, through the C API in the `rong_jscore_sys` crate.

use anyengine_backend::{Backend, COMPLETED, FAILED, Host, SLOTS};
use rong_jscore_sys::*;
use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::{copy_nonoverlapping, null, null_mut};
use std::slice;

// JavaScriptCore runs promise jobs before the outermost call to it returns, unless there is one of these. That
// is a C++ class, `JSC::VM::DrainMicrotaskDelayScope`, whose only field is a pointer to the VM.
unsafe extern "C" {
	#[link_name = "_ZN3JSC2VM24DrainMicrotaskDelayScope9incrementEv"]
	fn delay_jobs(scope: *const JSContextGroupRef);
	/// Runs the jobs.
	#[link_name = "_ZN3JSC2VM24DrainMicrotaskDelayScope9decrementEv"]
	fn stop_delaying_jobs(scope: *const JSContextGroupRef);
}

/// An owned `JSStringRef`.
struct Text(JSStringRef);

impl Text {
	fn new(text: &str) -> Self {
		let units: Vec<u16> = text.encode_utf16().collect();
		Text(unsafe { JSStringCreateWithCharacters(units.as_ptr(), units.len()) })
	}
}

impl Drop for Text {
	fn drop(&mut self) {
		if !self.0.is_null() {
			unsafe { JSStringRelease(self.0) }
		}
	}
}

thread_local!(static HOST: Cell<Option<Host>> = const { Cell::new(None) });

fn host() -> Host {
	HOST.get().expect("the engine has started")
}

type Args = *const JSValueRef;

unsafe fn number(cx: JSContextRef, args: Args, index: usize) -> f64 {
	unsafe { JSValueToNumber(cx, *args.add(index), null_mut()) }
}

/// The memory in the first two arguments.
unsafe fn memory<'a>(cx: JSContextRef, args: Args) -> &'a [u8] {
	unsafe {
		let (pointer, len) = (number(cx, args, 0) as usize, number(cx, args, 1) as usize);
		if len == 0 {
			&[]
		} else {
			slice::from_raw_parts(pointer as *const u8, len)
		}
	}
}

/// Defines functions with the parameters of a `JSObjectCallAsFunctionCallback`.
macro_rules! functions {
	($(fn $name:ident($cx:ident, $args:ident, $exception:ident) $body:block)*) => {$(
		unsafe extern "C" fn $name(
			$cx: JSContextRef,
			_: JSObjectRef,
			_: JSObjectRef,
			_: usize,
			$args: Args,
			$exception: *mut JSValueRef,
		) -> JSValueRef {
			unsafe { $body }
		}
	)*};
}

functions! {
	fn call(cx, args, _exception) {
		JSValueMakeNumber(cx, (host().call)(number(cx, args, 0) as i32) as f64)
	}

	fn from_utf8(cx, args, _exception) {
		JSValueMakeString(cx, Text::new(&String::from_utf8_lossy(memory(cx, args))).0)
	}

	fn to_utf8(cx, args, exception) {
		let text = Text(JSValueToStringCopy(cx, *args, exception));
		if !text.0.is_null() {
			let len = JSStringGetLength(text.0);
			let units = if len == 0 { &[] } else { slice::from_raw_parts(JSStringGetCharactersPtr(text.0), len) };
			(host().text)(String::from_utf16_lossy(units).as_bytes());
		}
		JSValueMakeUndefined(cx)
	}

	fn read(cx, args, exception) {
		new_buffer(cx, memory(cx, args), exception)
	}

	fn write(cx, args, exception) {
		let buffer = JSValueToObject(cx, *args.add(1), exception);
		let len = JSObjectGetArrayBufferByteLength(cx, buffer, exception);
		if len != 0 {
			let data = JSObjectGetArrayBufferBytesPtr(cx, buffer, exception);
			copy_nonoverlapping(data.cast(), number(cx, args, 0) as usize as *mut u8, len);
		}
		JSValueMakeUndefined(cx)
	}

	fn view(cx, args, exception) {
		let of = memory(cx, args);
		let pointer = of.as_ptr().cast_mut().cast();
		JSObjectMakeArrayBufferWithBytesNoCopy(cx, pointer, of.len(), None, null_mut(), exception)
	}
}

/// Makes an `ArrayBuffer`. The C API can only make one of memory that already exists.
unsafe fn new_buffer(cx: JSContextRef, content: &[u8], exception: *mut JSValueRef) -> JSObjectRef {
	unsafe extern "C" fn free(data: *mut c_void, len: *mut c_void) {
		drop(unsafe { Vec::<u64>::from_raw_parts(data.cast(), 0, len as usize) });
	}
	// So that it can be used as an array of anything.
	let mut data = Vec::<u64>::with_capacity(content.len().div_ceil(8).max(1));
	let (pointer, capacity) = (data.as_mut_ptr(), data.capacity());
	unsafe {
		copy_nonoverlapping(content.as_ptr(), pointer.cast(), content.len());
		std::mem::forget(data);
		let capacity = capacity as *mut c_void;
		JSObjectMakeArrayBufferWithBytesNoCopy(
			cx,
			pointer.cast(),
			content.len(),
			Some(free),
			capacity,
			exception,
		)
	}
}

pub struct Selected {
	cx: JSGlobalContextRef,
	enter: JSObjectRef,
	buffer: JSObjectRef,
	slots: *mut u64,
}

impl Selected {
	pub fn new(glue: &str, host: Host) -> Self {
		HOST.set(Some(host));
		unsafe {
			let cx = JSGlobalContextCreate(null_mut());
			delay_jobs(&JSContextGetGroup(cx));
			let function = |name, function| -> JSValueRef {
				JSObjectMakeFunctionWithCallback(cx, Text::new(name).0, Some(function))
			};
			let buffer = new_buffer(cx, &[0; SLOTS * 8], null_mut());
			let args = [
				function("call", call),
				function("fromUtf8", from_utf8),
				function("toUtf8", to_utf8),
				function("read", read),
				function("write", write),
				function("view", view),
				buffer,
			];
			let name = Text::new("anyengine");
			let glue = JSEvaluateScript(cx, Text::new(glue).0, null_mut(), name.0, 1, null_mut());
			assert!(!glue.is_null(), "anyengine's glue failed");
			let glue = glue.cast_mut();
			let enter = JSObjectCallAsFunction(cx, glue, null_mut(), args.len(), args.as_ptr(), null_mut());
			assert!(!enter.is_null(), "anyengine's glue failed");
			JSValueProtect(cx, enter);
			JSValueProtect(cx, buffer);
			let slots = JSObjectGetArrayBufferBytesPtr(cx, buffer, null_mut()).cast();
			Selected {
				cx,
				enter: enter.cast_mut(),
				buffer,
				slots,
			}
		}
	}

	fn enter_with(&self, function: i32, value: JSValueRef) -> bool {
		unsafe {
			let args = [JSValueMakeNumber(self.cx, function as f64), value];
			!JSObjectCallAsFunction(self.cx, self.enter, null_mut(), 2, args.as_ptr(), null_mut()).is_null()
		}
	}
}

impl Backend for Selected {
	fn slots(&self) -> *mut u64 {
		self.slots
	}

	fn enter(&self, function: i32) -> bool {
		self.enter_with(function, unsafe { JSValueMakeUndefined(self.cx) })
	}

	fn run(&self, source: &str, name: &str) -> bool {
		unsafe {
			let mut exception = null();
			let (source, name) = (Text::new(source), Text::new(name));
			let value = JSEvaluateScript(self.cx, source.0, null_mut(), name.0, 1, &mut exception);
			if value.is_null() {
				self.enter_with(FAILED, exception)
			} else {
				self.enter_with(COMPLETED, value)
			}
		}
	}

	fn run_jobs(&self) {
		unsafe {
			let vm = JSContextGetGroup(self.cx);
			stop_delaying_jobs(&vm);
			delay_jobs(&vm);
		}
	}
}

impl Drop for Selected {
	fn drop(&mut self) {
		unsafe {
			JSValueUnprotect(self.cx, self.enter);
			JSValueUnprotect(self.cx, self.buffer);
			JSGlobalContextRelease(self.cx);
		}
	}
}

#[unsafe(no_mangle)]
fn engine_start(glue: &str, host: Host) -> Box<dyn Backend> {
	Box::new(Selected::new(glue, host))
}
