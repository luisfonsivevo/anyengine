//! QuickJS-ng, through the `rquickjs-sys` crate.

use rquickjs_sys as js;
use std::ffi::c_void;
include!("../../quickjs_common.rs");

/// Makes an `ArrayBuffer` of memory that isn't its own.
unsafe fn view_buffer(cx: *mut js::JSContext, data: *mut u8, len: js::size_t) -> js::JSValue {
	/// QuickJS asks for this to free the memory.
	unsafe extern "C" fn keep(
		_: *mut js::JSRuntime,
		_: *mut c_void,
		_: *mut c_void,
		_: js::size_t,
	) -> *mut c_void {
		null_mut()
	}
	unsafe { js::JS_NewArrayBuffer(cx, data, len, 0, Some(keep), null_mut(), false) }
}
