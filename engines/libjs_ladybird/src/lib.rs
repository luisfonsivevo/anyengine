//! Ladybird's LibJS, through the `libjs-sys` crate.

use anyengine_backend::{Backend, COMPLETED, FAILED, Host, SLOTS};
use libjs_sys::ak::Utf16String;
use libjs_sys::ffi;
use libjs_sys::libjs_rust::api::{
	self, ArrayBuffer, ArrayBufferShared, CellRoot, Gc, Object, OwnedExecutionContext, PrimitiveString,
	RawNativeFunction, Realm, Script, Value, Vm,
};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::rc::{Rc, Weak};
use std::slice;

thread_local! {
	// LibJS has one event loop per thread, so engines on a thread share it.
	static EVENT_LOOP: RefCell<Weak<EventLoop>> = const { RefCell::new(Weak::new()) };
	static HOST: Cell<Option<Host>> = const { Cell::new(None) };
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

fn event_loop() -> Rc<EventLoop> {
	EVENT_LOOP.with_borrow_mut(|shared| {
		shared.upgrade().unwrap_or_else(|| {
			let new = Rc::new(EventLoop::attach());
			*shared = Rc::downgrade(&new);
			new
		})
	})
}

fn host() -> Host {
	HOST.get().expect("the engine has started")
}

type Result = api::ThrowCompletionOr<Value>;

fn number(vm: &Vm, index: usize) -> usize {
	vm.argument(index).as_f64() as usize
}

/// The memory in the first two arguments.
unsafe fn memory<'a>(vm: &Vm) -> &'a [u8] {
	let (pointer, len) = (number(vm, 0), number(vm, 1));
	if len == 0 {
		&[]
	} else {
		unsafe { slice::from_raw_parts(pointer as *const u8, len) }
	}
}

fn call(vm: &Vm) -> Result {
	Ok(Value::from_i32((host().call)(vm.argument(0).as_f64() as i32)))
}

fn from_utf8(vm: &Vm) -> Result {
	let text = String::from_utf8_lossy(unsafe { memory(vm) });
	Ok(Value::from_string(PrimitiveString::create_from_utf8(vm, &text)))
}

fn to_utf8(vm: &Vm) -> Result {
	(host().text)(vm.argument(0).to_primitive_string(vm)?.to_utf8().as_bytes());
	Ok(Value::UNDEFINED)
}

fn new_buffer(vm: &Vm, content: &[u8]) -> Gc<ArrayBuffer> {
	let realm = vm.current_realm().expect("a function runs in a realm");
	ArrayBuffer::create_from_bytes(vm, realm, content, ArrayBufferShared::No)
}

fn read(vm: &Vm) -> Result {
	Ok(Value::from_object(new_buffer(vm, unsafe { memory(vm) })))
}

fn write(vm: &Vm) -> Result {
	let buffer = vm
		.argument(1)
		.as_object()
		.downcast::<ArrayBuffer>()
		.expect("the argument is a buffer");
	let len = buffer.byte_length();
	if len != 0 {
		buffer.copy_to(0, unsafe {
			slice::from_raw_parts_mut(number(vm, 0) as *mut u8, len)
		});
	}
	Ok(Value::UNDEFINED)
}

/// LibJS only accepts memory from its own allocator.
fn view(_: &Vm) -> Result {
	Ok(Value::UNDEFINED)
}

/// Runs a script. LibJS reports a syntax error without making a JavaScript object of it.
fn run(vm: &Vm, realm: Gc<Realm>, source: &str, name: &str) -> Result {
	match Script::parse_with_filename(vm, &Utf16String::from_utf8(source), realm, name) {
		Ok(script) => vm.run_script(script, None),
		Err(errors) => {
			let message = errors
				.first()
				.map(|error| error.message.clone())
				.unwrap_or_default();
			vm.throw_completion_with_message(api::ErrorKind::SyntaxError, message)
		}
	}
}

pub struct Selected {
	// Declared in this order so that everything is dropped before the VM it belongs to.
	enter: CellRoot<Object>,
	_buffer: CellRoot<ArrayBuffer>,
	slots: *mut u64,
	realm: CellRoot<Realm>,
	context: OwnedExecutionContext,
	vm: Box<Vm>,
	_event_loop: Rc<EventLoop>,
}

impl Selected {
	pub fn new(glue: &str, host: Host) -> Self {
		HOST.set(Some(host));
		let event_loop = event_loop();
		let owned = Vm::create();
		let vm = &*owned;
		let context = Realm::initialize_host_defined_realm(vm, None, None)
			.unwrap_or_else(|_| panic!("LibJS could not create a global environment"));
		let realm = CellRoot::new(context.realm().expect("a new context has a realm"));
		let function = |name, function, parameters| {
			let name = api::PropertyKey::from_utf8(name);
			let function =
				RawNativeFunction::create(vm, function, parameters, &name, Some(realm.cell()), None, None);
			api::Root::new(vm, Value::from_object(function))
		};
		let functions = [
			function("call", api::raw_native!(call), 1),
			function("fromUtf8", api::raw_native!(from_utf8), 2),
			function("toUtf8", api::raw_native!(to_utf8), 1),
			function("read", api::raw_native!(read), 2),
			function("write", api::raw_native!(write), 2),
			function("view", api::raw_native!(view), 2),
		];
		let buffer = CellRoot::new(new_buffer(vm, &[0; SLOTS * 8]));
		let slots = buffer.cell().with_data_block(|block| block.data_at(0)).cast();
		let Ok(glue) = run(vm, realm.cell(), glue, "anyengine") else {
			panic!("anyengine's glue failed");
		};
		let glue = api::Root::new(vm, glue);
		let mut args: Vec<Value> = functions.iter().map(|function| function.value()).collect();
		args.push(Value::from_object(buffer.cell()));
		let Ok(enter) = api::call(vm, glue.value(), Value::UNDEFINED, &args) else {
			panic!("anyengine's glue failed");
		};
		let enter = CellRoot::new(enter.as_object());
		vm.pop_execution_context(); // pushed again when needed
		drop((glue, args, functions)); // which borrow the VM
		Selected {
			enter,
			_buffer: buffer,
			slots,
			realm,
			context,
			vm: owned,
			_event_loop: event_loop,
		}
	}

	fn within<R>(&self, f: impl FnOnce(&Vm) -> R) -> R {
		let vm = &*self.vm;
		vm.push_execution_context(NonNull::from(&*self.context));
		let result = f(vm);
		vm.pop_execution_context();
		result
	}

	/// LibJS runs promise jobs when the outermost of its calls returns, so this has it think that there is
	/// another one around `f`.
	fn without_jobs<R>(&self, f: impl FnOnce(&Vm) -> R) -> R {
		self.within(|vm| {
			let depth = vm.run_executable_depth();
			depth.set(depth.get() + 1);
			let result = f(vm);
			depth.set(depth.get() - 1);
			result
		})
	}

	fn enter_with(&self, vm: &Vm, function: i32, value: Value) -> bool {
		let enter = Value::from_object(self.enter.cell());
		api::call(vm, enter, Value::UNDEFINED, &[Value::from_i32(function), value]).is_ok()
	}
}

impl Backend for Selected {
	fn slots(&self) -> *mut u64 {
		self.slots
	}

	fn enter(&self, function: i32) -> bool {
		self.without_jobs(|vm| self.enter_with(vm, function, Value::UNDEFINED))
	}

	fn run(&self, source: &str, name: &str) -> bool {
		self.without_jobs(|vm| match run(vm, self.realm.cell(), source, name) {
			Ok(value) => self.enter_with(vm, COMPLETED, value),
			Err(thrown) => self.enter_with(vm, FAILED, thrown.value()),
		})
	}

	fn run_jobs(&self) {
		self.within(|vm| vm.run_queued_promise_jobs());
	}
}

#[unsafe(no_mangle)]
fn engine_start(glue: &str, host: Host) -> Box<dyn Backend> {
	Box::new(Selected::new(glue, host))
}
