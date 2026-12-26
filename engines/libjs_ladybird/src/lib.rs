//! Ladybird's LibJS, through the `libjs-sys` crate.

use anyengine_backend::{Backend, Print};
use libjs_sys::ak::Utf16String;
use libjs_sys::ffi;
use libjs_sys::libjs_rust::api::{
	self, CellRoot, Gc, Object, OwnedExecutionContext, Realm, Script, Value, Vm,
};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::rc::{Rc, Weak};

thread_local! {
	// LibJS has one event loop per thread, so engines on a thread share it and the VM, and get a
	// separate realm each.
	static HOST: RefCell<Weak<Host>> = const { RefCell::new(Weak::new()) };
	static PRINT: Cell<Option<Print>> = const { Cell::new(None) };
}

struct Host {
	vm: Box<Vm>,
	_event_loop: EventLoop, // declared second, so detached after the VM that uses it is gone
}

/// LibJS asks for timers to do maintenance such as collecting garbage while idle. anyengine has no
/// event loop to run them on, so these requests are dropped. LibJS also collects as it allocates.
struct EventLoop;

impl EventLoop {
	fn attach() -> Self {
		extern "C" fn schedule(_: *mut c_void, _: isize, _: u64, _: bool) {}
		extern "C" fn cancel(_: *mut c_void, _: isize) {}
		extern "C" fn wake(_: *mut c_void) {}
		extern "C" fn unsupported(_: *mut c_void, _: u32) {}
		let callbacks = ffi::Callbacks {
			schedule,
			cancel,
			wake,
			unsupported,
		};
		assert!(
			unsafe { ffi::tuki_core_attach(callbacks, null_mut(), null_mut()) },
			"LibJS failed to start"
		);
		EventLoop
	}
}

impl Drop for EventLoop {
	fn drop(&mut self) {
		unsafe { ffi::tuki_core_detach() }
	}
}

fn host() -> Rc<Host> {
	HOST.with_borrow_mut(|shared| {
		shared.upgrade().unwrap_or_else(|| {
			let event_loop = EventLoop::attach();
			let host = Rc::new(Host {
				vm: Vm::create(),
				_event_loop: event_loop,
			});
			*shared = Rc::downgrade(&host);
			host
		})
	})
}

fn print(vm: &Vm) -> api::ThrowCompletionOr<Value> {
	let text = vm.argument(0).to_primitive_string(vm)?.to_utf8();
	if let Some(print) = PRINT.get() {
		unsafe { print(text.as_ptr(), text.len()) }
	}
	Ok(Value::UNDEFINED)
}

/// Runs a script. LibJS reports a syntax error without making a JavaScript object of it, so that comes
/// back as the text that `encode` would have made.
fn run(vm: &Vm, realm: Gc<Realm>, source: &str, name: &str) -> Result<api::ThrowCompletionOr<Value>, String> {
	match Script::parse_with_filename(vm, &Utf16String::from_utf8(source), realm, name) {
		Ok(script) => Ok(vm.run_script(script, None)),
		Err(errors) => {
			let message = errors
				.first()
				.map(|error| error.message.replace('\0', ""))
				.unwrap_or_default();
			Err(format!("eSyntaxError\0\0{message}"))
		}
	}
}

pub struct Selected {
	// Declared in this order so that everything is dropped before the VM it belongs to.
	encode: CellRoot<Object>,
	realm: CellRoot<Realm>,
	context: OwnedExecutionContext,
	host: Rc<Host>,
}

impl Selected {
	pub fn new(prelude: &str, print_fn: Print) -> Self {
		PRINT.set(Some(print_fn));
		let host = host();
		let vm = &*host.vm;
		let context = Realm::initialize_host_defined_realm(vm, None, None)
			.unwrap_or_else(|_| panic!("LibJS could not create a global environment"));
		let realm = CellRoot::new(context.realm().expect("a new context has a realm"));
		realm.cell().global_object().define_native_function(
			vm,
			realm.cell(),
			&api::PropertyKey::from_utf8("__anyengine_print"),
			api::raw_native!(print),
			1,
			api::DEFAULT_ATTRIBUTES,
			None,
		);
		let encode = match run(vm, realm.cell(), prelude, "anyengine") {
			Ok(Ok(encode)) => CellRoot::new(encode.as_object()),
			_ => panic!("anyengine prelude failed"),
		};
		vm.pop_execution_context(); // eval pushes it again
		Selected {
			encode,
			realm,
			context,
			host,
		}
	}
}

impl Backend for Selected {
	fn eval(&mut self, source: &str, name: &str) -> String {
		let vm = &*self.host.vm;
		vm.push_execution_context(NonNull::from(&*self.context));
		let text = match run(vm, self.realm.cell(), source, name) {
			Err(syntax_error) => {
				vm.run_queued_promise_jobs();
				syntax_error
			}
			Ok(result) => {
				let failed = result.is_err();
				let value = api::Root::new(vm, result.unwrap_or_else(|thrown| thrown.value()));
				vm.run_queued_promise_jobs();
				let encode = Value::from_object(self.encode.cell());
				api::call(
					vm,
					encode,
					Value::UNDEFINED,
					&[Value::from_bool(failed), value.value()],
				)
				.and_then(|text| text.to_primitive_string(vm))
				.map_or_else(
					|_| "eError\0\0could not describe the result".into(),
					|text| text.to_utf8(),
				)
			}
		};
		vm.pop_execution_context();
		text
	}
}

#[unsafe(no_mangle)]
fn engine_start(prelude: &str, print: Print) -> Box<dyn Backend> {
	Box::new(Selected::new(prelude, print))
}
