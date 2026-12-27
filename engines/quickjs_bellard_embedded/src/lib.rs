//! Fabrice Bellard's QuickJS.

mod js;
use std::ffi::c_void;
include!("../../quickjs_common.rs");

/// Makes an `ArrayBuffer` of memory that isn't its own.
unsafe fn view_buffer(cx: *mut js::JSContext, data: *mut u8, len: usize) -> js::JSValue {
	unsafe extern "C" fn keep(_: *mut js::JSRuntime, _: *mut c_void, _: *mut c_void) {}
	unsafe { js::JS_NewArrayBuffer(cx, data, len, Some(keep), null_mut(), false) }
}
