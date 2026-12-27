//! wasm-bindgen, running in a native program. See build.rs.
#![allow(warnings)]
#![no_std]

include!(concat!(env!("OUT_DIR"), "/lib.rs"));

#[path = "../src/native.rs"]
pub mod native;

pub mod tied;

// What `#[wasm_bindgen]` calls the official `JsValue` when it makes `tied::JsValue`.
#[doc(hidden)]
pub use JsValue as __Raw;
