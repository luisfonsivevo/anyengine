// The JavaScript side of native.rs, for every engine. It does what the JavaScript that the `wasm-bindgen`
// command generates does, but finds out what to do while running. See `Start` in anyengine-backend.
(function (call, fromUtf8, toUtf8, read, write, view, slots) {
"use strict";

const global = globalThis;
// Scripts may change the built-ins, so these are kept. Everything that runs after `start` also has to do
// without the methods of built-in objects, and without what calls them unseen: `for` .. `of`, `...` and
// `[a, b] =` get an iterator, and adding to an array can run a setter of `Array.prototype`.
const {
  Array, ArrayBuffer, BigInt, BigInt64Array, BigUint64Array, Error, FinalizationRegistry, Float32Array,
  Float64Array, Function, Int8Array, Int16Array, Int32Array, JSON, Map, Math, Number, Object, RangeError,
  ReferenceError, Set, String, Symbol, SyntaxError, TypeError, Uint8Array, Uint8ClampedArray, Uint16Array,
  Uint32Array, WeakMap, encodeURIComponent, eval: globalEval,
} = global;
const { asIntN } = BigInt;
const { create, defineProperties, defineProperty, getOwnPropertyDescriptor, getOwnPropertyDescriptors, getPrototypeOf,
  setPrototypeOf } = Object;
const { parse, stringify } = JSON;
const { apply, construct, get: getProperty } = global.Reflect;
const uncurry = (f) => Function.prototype.call.bind(f);
const isWellFormed = uncurry(String.prototype.isWellFormed);
const toWellFormed = uncurry(String.prototype.toWellFormed);
const codePointAt = uncurry(String.prototype.codePointAt);
const charCodeAt = uncurry(String.prototype.charCodeAt);
const slice = uncurry(String.prototype.slice);
const toString = uncurry(Object.prototype.toString);
const { fromCodePoint } = String;
const { isArray } = Array;
const { fround } = Math;

// A copy of a built-in class that scripts can't change.
const safe = (Class) => {
  class Safe extends Class {}
  const { constructor, ...members } = getOwnPropertyDescriptors(Class.prototype);
  defineProperties(Safe.prototype, members);
  setPrototypeOf(Safe.prototype, null);
  return Safe;
};
const SafeMap = safe(Map), SafeSet = safe(Set), SafeWeakMap = safe(WeakMap);

// The same for arrays.
class List {
  constructor() { this.length = 0; }
}
setPrototypeOf(List.prototype, null);
const push = (list, value) => { list[list.length++] = value; };
const listOf = (first, second) => {
  const list = new List();
  push(list, first);
  if (second !== undefined) push(list, second);
  return list;
};
const mapped = (from, f) => {
  const list = new List();
  for (let i = 0; i < from.length; i++) push(list, f(from[i], i));
  return list;
};
// The items from `start` on.
const rest = (from, start) => {
  const list = new List();
  for (let i = start; i < from.length; i++) push(list, from[i]);
  return list;
};
const positionOf = (list, value) => {
  for (let i = 0; i < list.length; i++) if (list[i] === value) return i;
  return -1;
};
// Runs the functions in a list, from the last to the first.
const unwind = (list) => {
  for (let i = list.length - 1; i >= 0; i--) (0, list[i])();
};

// ---- Slots. All of these are the same memory.

const F64 = new Float64Array(slots);
const F32 = new Float32Array(slots);
const I64 = new BigInt64Array(slots);
const U64 = new BigUint64Array(slots);
const U32 = new Uint32Array(slots);
const I32 = new Int32Array(slots);

const RETURNED = 0, THREW = 1, PANICKED = 2, CAUGHT = 3;
const ARGUMENTS = F64.length - 8;
const MALLOC = -2, FREE = -3, DESTROY_CLOSURE = -4, DESCRIBE_IMPORT = -5, DESCRIBE_EXPORTS = -6,
  PRINT = -7;
const START = -1, COMPLETED = -2, FAILED = -3, CLONE = -4, DROP = -5, STOP = -7;

// How to put a value into a slot, and get it out.
const setU32 = (i, v) => { U32[2 * i] = v; };
const setF64 = (i, v) => { F64[i] = v; };
const setF32 = (i, v) => { F32[2 * i] = v; };
const setI64 = (i, v) => { I64[i] = v; };
const getU32 = (i) => U32[2 * i];
const getI32 = (i) => I32[2 * i];
const getF64 = (i) => F64[i];
const getF32 = (i) => F32[2 * i];
const getI64 = (i) => I64[i];
const getU64 = (i) => U64[i];

// ---- Values that Rust holds, by number. The first numbers are for values that Rust only borrows.

const STACK = 1024, RESERVED = STACK + 4, NULL = STACK + 1;
const ENGINE_BITS = 24, MAX = 2 ** ENGINE_BITS;
const FULL = MAX - 16; // The slots from here on are for errors, so that running out of the others can be one.
const EMPTY = create(null); // what is in those that aren't used
let engine = 0;
const heap = new List();
for (let i = 0; i < STACK; i++) push(heap, undefined);
push(heap, undefined);
push(heap, null);
push(heap, true);
push(heap, false);
let nextFree = heap.length;
let stack = STACK;

const index = (value) => {
  if (value >>> ENGINE_BITS !== engine) throw new Error("this value is from another JavaScript engine");
  return value & (MAX - 1);
};
const get = (value) => heap[index(value)];
const add = (value) => {
  const i = nextFree;
  if (i === FULL) throw new RangeError("too many JavaScript values are held by Rust");
  if (i === heap.length) push(heap, i + 1);
  nextFree = heap[i];
  heap[i] = value;
  return ((engine << ENGINE_BITS) | i) >>> 0;
};
const addError = (error) => {
  if (nextFree !== FULL) return add(error);
  for (let i = FULL; i < MAX; i++) {
    if (i === heap.length) push(heap, EMPTY);
    if (heap[i] !== EMPTY) continue;
    heap[i] = error;
    return ((engine << ENGINE_BITS) | i) >>> 0;
  }
  throw error;
};
const drop = (value) => {
  const i = index(value);
  if (i < RESERVED) return;
  if (i >= FULL) {
    heap[i] = EMPTY;
    return;
  }
  heap[i] = nextFree;
  nextFree = i;
};
const take = (value) => {
  const result = get(value);
  drop(value);
  return result;
};
const borrow = (value) => {
  if (stack === 1) throw new Error("out of js stack");
  heap[--stack] = value;
  return stack;
};

// ---- Calls to Rust.

class PanicError extends Error {}
defineProperty(PanicError.prototype, "name", { value: "PanicError", configurable: true, writable: true });
const panics = new SafeWeakMap(); // from each PanicError that Rust hasn't got back to its number

const returnedText = () => {
  const pointer = F64[ARGUMENTS], length = F64[ARGUMENTS + 1];
  const text = fromUtf8(pointer, length);
  free(pointer, length, 1);
  return text;
};
const run = (f) => {
  const status = call(f);
  if (status === RETURNED) return;
  if (status === THREW) throw take(U32[2]);
  const number = U32[2];
  const error = new PanicError(returnedText());
  panics.set(error, number);
  throw error;
};
const malloc = (size, align) => {
  if (size === 0) return align;
  F64[ARGUMENTS] = size;
  F64[ARGUMENTS + 1] = align;
  run(MALLOC);
  return F64[ARGUMENTS];
};
const free = (pointer, size, align) => {
  if (size === 0) return;
  F64[ARGUMENTS] = pointer;
  F64[ARGUMENTS + 1] = size;
  F64[ARGUMENTS + 2] = align;
  run(FREE);
};
// Leaves text in Rust's memory: its pointer and length are in the slots for arguments.
const store = (text) => {
  toUtf8(isWellFormed(text) ? text : toWellFormed(text));
};

// ---- Descriptions of types, as written by `WasmDescribe`.

const [
  I8_, U8_, I16_, U16_, I32_, U32_, I64_, U64_, I64_AS_F64, U64_AS_F64, I128_, U128_, F32_, F64_, BOOLEAN,
  FUNCTION, CLOSURE, CACHED_STRING, STRING, REF, REFMUT, LONGREF, SLICE, VECTOR, EXTERNREF, NAMED_EXTERNREF,
  ENUM, STRING_ENUM, DYNAMIC_UNION, RUST_STRUCT, CHAR, OPTIONAL, RESULT, UNIT, CLAMPED, NONNULL, RAW_POINTER,
  SEQ_MODE, NULLABLE,
] = Array(39).keys();
const ENGINE = 64; // not an official one: see `native::Engine`
const VIEW = 0, COPY = 1, ARRAY = 2, MODE_OF_VEC = 4, EXPLICIT_MODE = 8;

const stringEnums = new SafeMap();
const classes = new SafeMap();

const decode = (words) => {
  let at = 0;
  const next = () => words[at++];
  const text = () => {
    let result = "";
    for (let n = next(); n > 0; n--) result += fromCodePoint(next());
    return result;
  };
  const signature = () => {
    const shim = next(), parameters = new List();
    for (let n = next(); n > 0; n--) push(parameters, type(false));
    return { shim, parameters, returns: type(false), inner: type(false) };
  };
  const type = (clamped) => {
    const kind = next();
    switch (kind) {
      case U8_: return { kind, clamped };
      case FUNCTION: return { kind, signature: signature() };
      case CLOSURE: {
        const owned = next() === 1, mutable = next() === 1;
        next(); // FUNCTION
        return { kind, owned, mutable, signature: signature() };
      }
      case LONGREF: {
        const of = type(clamped);
        return of.kind === EXTERNREF || of.kind === NAMED_EXTERNREF ? of : { kind: REF, of };
      }
      case REF: case REFMUT: case SLICE: case VECTOR: case OPTIONAL: case NULLABLE: case RESULT:
        return { kind, of: type(clamped) };
      case CLAMPED: return type(true);
      case NAMED_EXTERNREF: text(); return { kind: EXTERNREF };
      case ENUM: {
        text();
        const hole = next();
        text(); next();
        return { kind, hole };
      }
      case STRING_ENUM: {
        const name = text(), count = next(), crate = text(), module = next();
        return { kind, count, values: stringEnums.get(`${name}\0${crate}\0${module}`) };
      }
      case DYNAMIC_UNION: {
        text(); text(); next();
        for (let n = next(); n > 0; n--) type(clamped);
        return { kind: EXTERNREF };
      }
      case RUST_STRUCT: {
        const name = text();
        return { kind, class: `${name}\0${text()}` };
      }
      case SEQ_MODE: {
        const mode = next() & ~(MODE_OF_VEC | EXPLICIT_MODE);
        return { ...type(clamped), mode };
      }
      default: return { kind };
    }
  };
  return type(false);
};

// ---- Sequences.

const arrays = {
  [I8_]: Int8Array, [U8_]: Uint8Array, [I16_]: Int16Array, [U16_]: Uint16Array, [I32_]: Int32Array,
  [U32_]: Uint32Array, [I64_]: BigInt64Array, [U64_]: BigUint64Array, [I64_AS_F64]: BigInt64Array,
  [U64_AS_F64]: BigUint64Array, [F32_]: Float32Array, [F64_]: Float64Array,
};
const arrayOf = (element) => (element.clamped ? Uint8ClampedArray : arrays[element.kind]);
const isValue = (element) => element.kind === EXTERNREF || element.kind === RUST_STRUCT;

// The memory of an element that is neither a number nor a value: one number, or for text two.
const cell = (element) => {
  switch (element.kind) {
    case BOOLEAN: case CHAR: case STRING_ENUM: return { array: Uint32Array, size: 4 };
    case ENUM: return { array: Float64Array, size: 8 };
    case STRING: case CACHED_STRING: return { array: Float64Array, size: 16 };
  }
  throw new TypeError("unsupported element type");
};

// Makes a real array, for scripts.
const toArray = (length, get) => {
  const array = new Array(length);
  for (let i = 0; i < length; i++) {
    defineProperty(array, i, { __proto__: null, value: get(i), writable: true, enumerable: true, configurable: true });
  }
  return array;
};

// Makes a JavaScript array of a sequence in Rust's memory. It is always a copy, as Rust may free the memory.
const load = (element, mode, owned, pointer, length) => {
  const array = arrayOf(element);
  if (array) {
    const size = length * array.BYTES_PER_ELEMENT;
    const result = new array(read(length === 0 ? 0 : pointer, size));
    if (owned) free(pointer, size, array.BYTES_PER_ELEMENT);
    return mode === ARRAY ? toArray(length, (i) => result[i]) : result;
  }
  if (isValue(element)) {
    const values = new Uint32Array(read(length === 0 ? 0 : pointer, length * 4));
    const result = toArray(length, (i) => (owned ? take(values[i]) : get(values[i])));
    if (owned) free(pointer, length * 4, 4);
    return result;
  }
  const of = element.kind === REF ? element.of : element;
  if (of.kind === EXTERNREF) {
    const values = new Uint32Array(read(length === 0 ? 0 : pointer, length * 4));
    const result = toArray(length, (i) => get(values[i]));
    free(pointer, length * 4, 4);
    return result;
  }
  // Rust has made these cells for this call, so they are always to be freed, but the text they are
  // about isn't.
  const { array: words, size } = cell(of);
  const cells = new words(read(length === 0 ? 0 : pointer, length * size));
  const result = toArray(length, (i) => {
    switch (of.kind) {
      case BOOLEAN: return cells[i] !== 0;
      case CHAR: return fromCodePoint(cells[i]);
      case ENUM: return cells[i];
      case STRING_ENUM: return of.values[cells[i]];
      default: return fromUtf8(cells[2 * i], cells[2 * i + 1]);
    }
  });
  free(pointer, length * size, words.BYTES_PER_ELEMENT);
  return result;
};

// Makes a typed array that is Rust's memory, for the unsafe functions that promise so. LibJS can't.
const share = (element, pointer, length) => {
  const array = arrayOf(element);
  const buffer = length === 0 ? new ArrayBuffer(0) : view(pointer, length * array.BYTES_PER_ELEMENT);
  return buffer ? new array(buffer) : load(element, VIEW, false, pointer, length);
};

// Copies a JavaScript array to new memory, and returns its address.
const save = (element, value, undo) => {
  const length = value.length;
  let data;
  const array = arrayOf(element);
  if (array) {
    data = new array(length);
    for (let i = 0; i < length; i++) data[i] = value[i];
  } else if (isValue(element)) {
    data = new Uint32Array(length);
    for (let i = 0; i < length; i++) data[i] = add(value[i]);
    if (undo) push(undo, () => { for (let i = 0; i < length; i++) drop(data[i]); });
  } else {
    data = new (cell(element).array)(length);
    const writer = parameter(element), out = new List();
    for (let i = 0; i < length; i++) {
      out.length = 0;
      writer.write(value[i], out);
      data[i] = out[0];
    }
  }
  const pointer = malloc(data.byteLength, data.BYTES_PER_ELEMENT);
  if (length !== 0) write(pointer, data.buffer);
  if (undo) push(undo, () => free(pointer, data.byteLength, data.BYTES_PER_ELEMENT));
  return pointer;
};

// ---- Conversions to JavaScript.
//
// `result(type)` returns a function that makes a value out of the slots from `i` on. What it adds to
// `after` is done when the call it is for has returned.

const NO_U32 = 0xffffff, NULL_U32 = 0xfffffe;
const NO_F64 = Number.MAX_SAFE_INTEGER, NULL_F64 = Number.MAX_SAFE_INTEGER - 1;

const optional = (slot, none, nothing, value) => (i, after) => {
  const v = slot(i);
  return v === none ? undefined : v === nothing ? null : value(v, i, after);
};
const same = (v) => v;

const integer = (kind) => {
  switch (kind) {
    case I8_: case I16_: case I32_: return getI32;
    case U8_: case U16_: case U32_: return getU32;
    case I64_AS_F64: case U64_AS_F64: case F64_: case ENUM: case RAW_POINTER: case NONNULL: return getF64;
    case I64_: return getI64;
    case U64_: return getU64;
    case F32_: return getF32;
  }
};
const int128 = (signed, i) =>
  getU64(i) | ((signed ? getI64(i + 1) : getU64(i + 1)) << 64n);

const result = (type, borrowed) => {
  const { kind, of } = type;
  const number = integer(kind);
  if (number) return number;
  switch (kind) {
    case UNIT: return () => undefined;
    case BOOLEAN: return (i) => U32[2 * i] !== 0;
    case CHAR: return (i) => fromCodePoint(U32[2 * i]);
    case EXTERNREF: return borrowed ? (i) => get(U32[2 * i]) : (i) => take(U32[2 * i]);
    case I128_: return (i) => int128(true, i);
    case U128_: return (i) => int128(false, i);
    case STRING_ENUM: return (i) => type.values[U32[2 * i]];
    case RUST_STRUCT: return (i) => classes.get(type.class).wrap(F64[i]);
    case CACHED_STRING: case STRING: return (i) => {
      const pointer = F64[i], length = F64[i + 1];
      const text = fromUtf8(pointer, length);
      if (!borrowed) free(pointer, length, 1);
      return text;
    };
    case VECTOR: return (i) => load(of, type.mode, true, F64[i], F64[i + 1]);
    case SLICE:
      if (type.live && arrayOf(of)) return (i) => share(of, F64[i], F64[i + 1]);
      return (i) => load(of, type.mode, false, F64[i], F64[i + 1]);
    case REFMUT: if (of.kind === SLICE && arrayOf(of.of) && !type.live) return (i, after) => {
      // What JavaScript writes to the copy goes back when it returns.
      const pointer = F64[i], array = load(of.of, type.mode, false, pointer, F64[i + 1]);
      if (array.length !== 0) push(after, () => { if (array.byteLength !== 0) write(pointer, array.buffer); });
      return array;
    };
    // falls through
    case REF: {
      const { mode, live } = type;
      return result({ ...of, mode, live, mutable: of.mutable || type.mutable || kind === REFMUT }, true);
    }
    case FUNCTION: case CLOSURE: return closure(type);
    case OPTIONAL: return result_optional(of, borrowed, false, true, type.mode);
    case NULLABLE: return of.kind === OPTIONAL
      ? result_optional(of.of, borrowed, true, true, type.mode)
      : result_optional(of, borrowed, true, false, type.mode);
    case RESULT: {
      const ok = result(of);
      return (i, after) => {
        if (U32[2 * (i + 3)] !== 0) throw take(U32[2 * (i + 2)]);
        return ok(i, after);
      };
    }
  }
  throw new TypeError("a type can't go from Rust to JavaScript");
};

const result_optional = (type, borrowed, nullable, undefinable, mode) => {
  const { kind, of } = type;
  const nothing = (v) => (nullable ? v : NaN); // never equal to anything if null isn't possible
  switch (kind) {
    case REF: case REFMUT:
      return result_optional({ ...of, mutable: kind === REFMUT }, true, nullable, undefinable, mode);
    case OPTIONAL: return result_optional(of, borrowed, nullable, true, mode);
    case EXTERNREF: return borrowed ? (i) => get(U32[2 * i]) : (i) => take(U32[2 * i]);
    case I8_: case I16_: return optional(getI32, NO_U32, nothing(NULL_U32), same);
    case U8_: case U16_: return optional(getU32, NO_U32, nothing(NULL_U32), same);
    case BOOLEAN: return optional(getU32, NO_U32, nothing(NULL_U32), (v) => v !== 0);
    case CHAR: return optional(getU32, NO_U32, nothing(NULL_U32), (v) => fromCodePoint(v));
    case I32_: case U32_: case F32_: case I64_AS_F64: case U64_AS_F64: case RAW_POINTER:
      return optional(getF64, NO_F64, nothing(NULL_F64), same);
    case NONNULL: return nullable
      ? optional(getF64, NO_F64, NULL_F64, same) : optional(getF64, 0, NaN, same);
    case ENUM: return optional(getF64, type.hole, nothing(NULL_F64), same);
    case STRING_ENUM: return optional(getU32, type.count + 1, nothing(type.count + 2), (v) => type.values[v]);
    case I64_: return optional(getU32, 0, nothing(2), (_, i) => getI64(i + 1));
    case U64_: return optional(getU32, 0, nothing(2), (_, i) => getU64(i + 1));
    case F64_: return optional(getU32, 0, nothing(2), (_, i) => getF64(i + 1));
    case I128_: return optional(getU32, 0, nothing(2), (_, i) => int128(true, i + 1));
    case U128_: return optional(getU32, 0, nothing(2), (_, i) => int128(false, i + 1));
    case RUST_STRUCT: return optional(getF64, 0, nothing(1), (v) => classes.get(type.class).wrap(v));
    case STRING: case CACHED_STRING: case VECTOR: case SLICE: {
      const value = type.mutable ? result({ kind: REFMUT, of: type, mode }) : result({ ...type, mode }, borrowed);
      return (i, after) => F64[i] !== 0 ? value(i, after)
        : nullable && (F64[i + 1] === NULL || !undefinable) ? null : undefined;
    }
  }
  throw new TypeError("an optional type can't go from Rust to JavaScript");
};

// ---- Conversions to Rust.
//
// `parameter(type)` returns the functions that put its numbers into slots, and `write(value, out, after)`,
// which adds those numbers to `out`. What it adds to `undo` is done if Rust isn't called after all.

// Passes an object of an exported class. If there are more arguments, its pointer is only looked up after
// they all turned out to be right: JavaScript can still use an object that Rust didn't get to own, and
// one that was passed twice can't be used again once Rust owns it.
const writeStruct = (type, borrowed, v, out, undo, late) => {
  const c = classes.get(type.class);
  c.borrow(v); // throws if it isn't one
  const at = out.length;
  push(out, 0);
  const resolve = () => {
    out[at] = borrowed ? c.borrow(v) : c.consume(v);
    const pointer = out[at];
    if (!borrowed && undo) push(undo, () => c.free(pointer, true));
  };
  if (late) push(late, resolve);
  else resolve();
};

const parameter = (type, borrowed) => {
  const { kind, of } = type;
  switch (kind) {
    case UNIT: return { slots: [], write() {} };
    case ENGINE: return { slots: [], write() {}, hidden: true };
    case I8_: case U8_: case I16_: case U16_: case I32_: case U32_:
      return { slots: [setU32], write(v, out) { push(out, +v); } };
    case BOOLEAN: return { slots: [setU32], write(v, out) { push(out, v ? 1 : 0); } };
    case CHAR: return { slots: [setU32], write(v, out) {
      if (typeof v !== "string") throw new TypeError("c.codePointAt is not a function");
      const c = codePointAt(v, 0);
      if (c >= 0xd800 && c < 0xe000) throw new Error(`expected a valid Unicode scalar value, found ${c}`);
      push(out, c ?? 0); // of an empty string
    } };
    case I64_AS_F64: case U64_AS_F64: case RAW_POINTER: case F64_: case ENUM:
      return { slots: [setF64], write(v, out) { push(out, +v); } };
    case NONNULL: return { slots: [setF64], write(v, out) {
      if (typeof v !== "number" || v === 0) throw new Error(`expected a number argument that is not 0, found ${v}`);
      push(out, v);
    } };
    case F32_: return { slots: [setF32], write(v, out) { push(out, +v); } };
    case I64_: case U64_: return { slots: [setI64], write(v, out) { push(out, asIntN(64, v)); } };
    case I128_: case U128_: return { slots: [setI64, setI64], write(v, out) { push(out, v); push(out, v >> 64n); } };
    case STRING_ENUM: return { slots: [setU32], write(v, out) {
      const i = positionOf(type.values, v);
      push(out, i < 0 ? type.count : i);
    } };
    case EXTERNREF: return borrowed
      ? { slots: [setU32], write(v, out, after) { push(out, borrow(v)); push(after, () => { heap[stack++] = undefined; }); } }
      : { slots: [setU32], write(v, out, after, undo) {
        const value = add(v);
        push(out, value);
        if (undo) push(undo, () => drop(value));
      } };
    case RUST_STRUCT: return { slots: [setF64], write(v, out, after, undo, late) {
      writeStruct(type, borrowed, v, out, undo, late);
    } };
    case STRING: case CACHED_STRING: return { slots: [setF64, setF64], write(v, out, after, undo) {
      store(v);
      const pointer = F64[ARGUMENTS], length = F64[ARGUMENTS + 1];
      push(out, pointer);
      push(out, length);
      if (undo) push(undo, () => free(pointer, length, 1));
    } };
    case VECTOR: case SLICE: return { slots: [setF64, setF64], write(v, out, after, undo) {
      push(out, save(of, v, undo));
      push(out, v.length);
    } };
    case REFMUT: if (of.kind === SLICE) return { slots: [setF64, setF64, setU32], write(v, out, after, undo) {
      const pointer = save(of.of, v, undo), value = add(v);
      push(out, pointer);
      push(out, v.length);
      push(out, value);
      if (undo) push(undo, () => drop(value));
    } };
    // falls through
    case REF: return parameter(of, true);
    case OPTIONAL: return parameter_optional(of, borrowed, false, true);
    case NULLABLE: return of.kind === OPTIONAL
      ? parameter_optional(of.of, borrowed, true, true) : parameter_optional(of, borrowed, true, false);
  }
  throw new TypeError("a type can't go from JavaScript to Rust");
};

const parameter_optional = (type, borrowed, nullable, undefinable) => {
  const { kind, of } = type;
  // undefined, null or something else. If null isn't told apart, it counts as undefined.
  const which = (v) => {
    if (undefinable && (v === undefined || (!nullable && v === null))) return 0;
    if (nullable && v === null) return 2;
    return 1;
  };
  const one = (slot, none, nothing, value) => ({ slots: [slot], write(v, out, after, undo, late) {
    const w = which(v);
    if (w === 1) value(v, out, undo, late);
    else push(out, w === 0 ? none : nothing);
  } });
  const converted = (slot, none, nothing, value) => one(slot, none, nothing, (v, out) => push(out, value(v)));
  const tagged = (slot, none, first, second) => ({
    slots: second ? [setU32, slot, slot] : [setU32, slot],
    write(v, out) {
      const w = which(v);
      push(out, w);
      push(out, w === 1 ? first(v) : none);
      if (second) push(out, w === 1 ? second(v) : none);
    },
  });
  switch (kind) {
    case REF: case REFMUT: return parameter_optional(of, true, nullable, undefinable);
    case OPTIONAL: return parameter_optional(of, borrowed, nullable, true);
    case EXTERNREF: return one(setU32, 0, NULL, (v, out, undo) => {
      const value = add(v);
      push(out, value);
      if (undo) push(undo, () => drop(value));
    });
    case I8_: case U8_: case I16_: case U16_: return converted(setU32, NO_U32, NULL_U32, (v) => +v);
    case BOOLEAN: return converted(setU32, NO_U32, NULL_U32, (v) => (v ? 1 : 0));
    case CHAR: {
      const inner = parameter(type);
      return converted(setU32, NO_U32, NULL_U32, (v) => { const out = new List(); inner.write(v, out); return out[0]; });
    }
    case I32_: return converted(setF64, NO_F64, NULL_F64, (v) => v >> 0);
    case U32_: return converted(setF64, NO_F64, NULL_F64, (v) => v >>> 0);
    case F32_: return converted(setF64, NO_F64, NULL_F64, fround);
    case I64_AS_F64: case U64_AS_F64: case RAW_POINTER: return converted(setF64, NO_F64, NULL_F64, Number);
    case NONNULL: return nullable ? converted(setF64, NO_F64, NULL_F64, Number) : converted(setF64, 0, 0, Number);
    case ENUM: return converted(setF64, type.hole, NULL_F64, (v) => +v);
    case STRING_ENUM: return converted(setU32, type.count + 1, type.count + 2, (v) => {
      const i = positionOf(type.values, v);
      return i < 0 ? type.count : i;
    });
    case RUST_STRUCT: return one(setF64, 0, 1, (v, out, undo, late) => {
      writeStruct(type, borrowed, v, out, undo, late);
    });
    case F64_: return tagged(setF64, 0, (v) => +v);
    case I64_: case U64_: return tagged(setI64, 0n, (v) => asIntN(64, v));
    case I128_: case U128_: return tagged(setI64, 0n, same, (v) => v >> 64n);
    case STRING: case CACHED_STRING: case VECTOR: case SLICE: {
      const inner = parameter(type, borrowed);
      return { slots: inner.slots, write(v, out, after, undo) {
        const w = which(v);
        if (w === 1) inner.write(v, out, after, undo);
        else {
          push(out, 0);
          push(out, w === 2 ? NULL : 0);
        }
      } };
    }
  }
  throw new TypeError("an optional type can't go from JavaScript to Rust");
};

// ---- Functions.

// Returns a function that calls a Rust one. `receivers` is how many numbers come before the arguments that
// the signature describes, each of which has four slots. The first of these can be a function that returns it.
const rustFunction = (shim, receivers, { parameters, returns }) => {
  const writers = mapped(parameters, (type) => parameter(type));
  const value = result(returns);
  const count = writers.length;
  return (first, second, args) => {
    const out = new List(), after = new List(), undo = new List(), late = new List();
    try {
      try {
        for (let i = 0, a = 0; i < count; i++) {
          if (!writers[i].hidden) writers[i].write(a < args.length ? args[a] : undefined, out, after, undo, late), a++;
        }
        if (typeof first === "function") first = first(undo);
        for (let i = 0; i < late.length; i++) (0, late[i])();
      } catch (error) {
        unwind(undo);
        throw error;
      }
      if (receivers > 0) F64[1] = first;
      if (receivers > 1) F64[2] = second;
      for (let i = 0, at = 1 + receivers, o = 0; i < count; i++, at += 4) {
        const { slots } = writers[i];
        for (let s = 0; s < slots.length; s++) (0, slots[s])(at + s, out[o++]);
      }
      run(shim);
      return value(1, after);
    } finally {
      unwind(after);
    }
  };
};

const destroy = (state) => {
  states.delete(state);
  F64[ARGUMENTS] = state.a;
  F64[ARGUMENTS + 1] = state.b;
  state.a = 0;
  run(DESTROY_CLOSURE);
};
const SafeRegistry = safe(FinalizationRegistry);
const states = new SafeSet(); // of the closures that JavaScript owns, to destroy when the engine stops
const closures = new SafeRegistry(destroy);

const closure = ({ kind, owned, mutable, signature }) => {
  let f; // made when first needed, as a type can contain itself
  const invoke = (state, args) => {
    f ??= rustFunction(signature.shim, 2, signature);
    const a = state.a;
    if (!mutable) return f(a, state.b, args);
    // Rust reports it if a closure that is running is called again.
    state.a = 0;
    try { return f(a, state.b, args); } finally { state.a = a; }
  };
  if (owned) return (i) => {
    const state = { a: F64[i], b: F64[i + 1], count: 1 };
    const real = (...args) => {
      state.count++;
      try { return invoke(state, args); } finally { real._wbg_cb_unref(); }
    };
    real._wbg_cb_unref = () => {
      if (--state.count === 0) {
        closures.unregister(state);
        destroy(state);
      }
    };
    states.add(state);
    closures.register(real, state, state);
    return real;
  };
  return (i, after) => {
    const state = { a: F64[i], b: F64[i + 1] };
    const real = (...args) => invoke(state, args);
    if (kind === FUNCTION) push(after, () => { state.a = 0; });
    else real._wbg_cb_unref = () => { state.a = 0; };
    return real;
  };
};

// ---- Imports.

const debugString = (value) => {
  switch (typeof value) {
    case "number": case "boolean": case "undefined": return `${value}`;
    case "string": return stringify(value);
    case "bigint": return `${value}n`;
    case "symbol": return value.description !== undefined ? `Symbol(${value.description})` : "Symbol";
    case "function":
      return typeof value.name === "string" && value.name !== "" ? `Function(${value.name})` : "Function";
  }
  if (value === null) return "null";
  if (isArray(value)) {
    let text = "[";
    for (let i = 0; i < value.length; i++) text += (i ? ", " : "") + debugString(value[i]);
    return text + "]";
  }
  if (value instanceof Error) return `${value.name}: ${value.message}\n${value.stack}`;
  const name = slice(toString(value), "[object ".length, -1);
  if (name === "Object") {
    try { return "Object(" + stringify(value) + ")"; } catch { return "Object"; }
  }
  return name;
};

const unsupported = (what) => () => { throw new Error(`${what} is only available in WebAssembly`); };

const intrinsics = {
  jsval_eq: (a, b) => a === b,
  jsval_loose_eq: (a, b) => a == b,
  is_function: (a) => typeof a === "function",
  is_undefined: (a) => a === undefined,
  is_null: (a) => a === null,
  is_null_or_undefined: (a) => a == null,
  is_object: (a) => typeof a === "object" && a !== null,
  is_symbol: (a) => typeof a === "symbol",
  is_string: (a) => typeof a === "string",
  is_bigint: (a) => typeof a === "bigint",
  typeof: (a) => typeof a,
  in: (a, b) => a in b,
  is_falsy: (a) => !a,
  try_into_number: (a) => { try { return +a; } catch (e) { return e; } },
  neg: (a) => -a,
  bit_and: (a, b) => a & b,
  bit_or: (a, b) => a | b,
  bit_xor: (a, b) => a ^ b,
  bit_not: (a) => ~a,
  shl: (a, b) => a << b,
  shr: (a, b) => a >> b,
  unsigned_shr: (a, b) => a >>> b,
  add: (a, b) => a + b,
  sub: (a, b) => a - b,
  div: (a, b) => a / b,
  checked_div: (a, b) => {
    try { return a / b; } catch (e) { if (e instanceof RangeError) return e; throw e; }
  },
  mul: (a, b) => a * b,
  rem: (a, b) => a % b,
  pow: (a, b) => a ** b,
  lt: (a, b) => a < b,
  le: (a, b) => a <= b,
  ge: (a, b) => a >= b,
  gt: (a, b) => a > b,
  number_get: (a) => (typeof a === "number" ? a : undefined),
  string_get: (a) => (typeof a === "string" ? a : undefined),
  boolean_get: (a) => (typeof a === "boolean" ? a : undefined),
  bigint_get_as_i64: (a) => (typeof a === "bigint" ? a : undefined),
  // The argument is a copy of the bytes, and Rust reads text that isn't quite UTF-8 in the same way.
  string_from_utf8_lossy: (bytes) => {
    const pointer = malloc(bytes.byteLength, 1);
    try {
      if (bytes.byteLength !== 0) write(pointer, bytes.buffer);
      return fromUtf8(pointer, bytes.byteLength);
    } finally { free(pointer, bytes.byteLength, 1); }
  },
  throw: (message) => { throw new Error(message); },
  rethrow: (error) => { throw error; },
  exports: () => exports,
  memory: unsupported("wasm_bindgen::memory()"),
  module: unsupported("wasm_bindgen::module()"),
  instance: unsupported("wasm_bindgen::instance()"),
  function_table: unsupported("wasm_bindgen::function_table()"),
  debug_string: debugString,
  copy_to_typed_array: (from, to) => {
    const bytes = new Uint8Array(to.buffer, to.byteOffset, to.byteLength);
    for (let i = 0; i < from.length; i++) bytes[i] = from[i];
  },
  externref_heap_live_count: () => {
    let count = heap.length - RESERVED;
    for (let i = nextFree; i < heap.length; i = heap[i]) count--;
    return count;
  },
  panic_error: (message) => new PanicError(message),
  reinit: () => {},
  // Whether Rust code can stop in the middle to wait for a promise.
  jspi_in_context: () => false,
};

// Whether this can only be a name, instead of other code. Not with a regular expression, as those change
// `RegExp.lastMatch` and others that a program may be using.
const isIdentifier = (name) => {
  for (let i = 0; i < name.length; i++) {
    const c = charCodeAt(name, i);
    const letter = (c | 32) >= 97 && (c | 32) <= 122, digit = c >= 48 && c <= 57 && i > 0;
    if (!letter && !digit && c !== 36 && c !== 95 && c < 128) return false;
  }
  return name !== "";
};

// The value of a global name, including one that a script has declared with `let`, `const` or `class`.
const lookup = (name) => {
  // Not `global[name]`, which LibJS gets wrong for a global that nothing has used yet, once it has
  // compiled this.
  const value = getProperty(global, name);
  if (value !== undefined || name in global) return value;
  if (!isIdentifier(name)) throw new ReferenceError(`${name} is not defined`);
  return globalEval(name);
};

const place = ({ crate, module, raw, inline, path, prefixes }) => {
  const name = path[0];
  let base;
  if (inline !== undefined) base = () => evaluate(inline, crate)[name];
  else if (module !== undefined) base = () => loadModule(module, crate)[name];
  else if (raw !== undefined) base = () => { throw new Error(`there is no module "${raw}"`); };
  else if (prefixes?.length > 0) base = () => {
    for (let i = -1; i < prefixes.length; i++) {
      try {
        const value = lookup((i < 0 ? "" : prefixes[i]) + name);
        if (value !== undefined) return value;
      } catch {}
    }
    return () => { throw new Error(`${name} is not defined`); };
  };
  else base = () => lookup(name);
  if (path.length === 1) return base;
  return () => {
    let value = base();
    for (let i = 1; i < path.length; i++) value = value[path[i]];
    return value;
  };
};
// Calls the function at this place, on what it is a property of.
const caller = (import_) => {
  const { path } = import_;
  if (path.length === 1) {
    const f = place(import_);
    return (args) => apply(callable(f(), path), undefined, args);
  }
  const owner = new List();
  for (let i = 0; i < path.length - 1; i++) push(owner, path[i]);
  const this_ = place({ ...import_, path: owner }), name = path[path.length - 1];
  return (args) => {
    const object = this_();
    return apply(callable(object[name], path), object, args);
  };
};
const callable = (f, path) => {
  if (typeof f === "function") return f;
  let text = path[0];
  for (let i = 1; i < path.length; i++) text += "." + path[i];
  throw new TypeError(`${text} is not a function`);
};

const inherited = (object, name) => {
  for (; object; object = getPrototypeOf(object)) {
    const descriptor = getOwnPropertyDescriptor(object, name);
    if (descriptor) return descriptor;
  }
  return {};
};

// What an import does with its arguments, which are in a list.
const action = (import_) => {
  const { kind, name, field, structural } = import_;
  if (import_.raw === "__wbindgen_placeholder__") {
    const f = intrinsics[slice(name, "__wbindgen_".length)];
    if (!f) throw new Error(`${name} is not supported`);
    return (a) => f(a[0], a[1]);
  }
  if (kind === "function") return caller(import_);
  const class_ = place(import_);
  const call = (object, args) => apply(callable(object[name], listOf(name)), object, args);
  if (import_.static) {
    switch (kind) {
      case "constructor": return (args) => construct(class_(), args);
      case "method": return (args) => call(class_(), args);
      case "get": return structural ? () => class_()[field]
        : () => apply(inherited(class_(), field).get, class_(), new List());
      case "set": return structural ? (a) => { class_()[field] = a[0]; }
        : (a) => { apply(inherited(class_(), field).set, class_(), a); };
      case "getIndex": return (a) => class_()[a[0]];
      case "setIndex": return (a) => { class_()[a[0]] = a[1]; };
      case "deleteIndex": return (a) => { delete class_()[a[0]]; };
    }
  }
  switch (kind) {
    case "method": return structural ? (a) => call(a[0], rest(a, 1))
      : (a) => apply(class_().prototype[name], a[0], rest(a, 1));
    case "get": return structural ? (a) => a[0][field]
      : (a) => apply(inherited(class_().prototype, field).get, a[0], new List());
    case "set": return structural ? (a) => { a[0][field] = a[1]; }
      : (a) => { apply(inherited(class_().prototype, field).set, a[0], listOf(a[1])); };
    case "getIndex": return (a) => a[0][a[1]];
    case "setIndex": return (a) => { a[0][a[1]] = a[2]; };
    case "deleteIndex": return (a) => { delete a[0][a[1]]; };
  }
  throw new Error(`unknown kind of import: ${kind}`);
};

// Returns a function that does what the import is for, with the arguments in the slots, and puts the
// result there.
const bind = (import_) => {
  let out;
  switch (import_.kind) {
    case "string": return () => { U32[2] = add(import_.string); };
    case "wrap": return () => { U32[2] = add(classes.get(import_.class).wrap(F64[1])); };
    case "unwrap": return () => { F64[1] = classes.get(import_.class).unwrap(get(U32[2])); };
    case "class": return () => { U32[2] = add(classes.get(import_.class).class); };
    case "linkTo": return () => {
      out ??= writer({ kind: STRING });
      out("data:application/javascript," + encodeURIComponent(import_.source ?? moduleSource(import_.module, import_.crate)));
    };
    case "instanceof": {
      const class_ = place(import_);
      return () => {
        let is = false;
        const value = get(U32[2]);
        try { is = value instanceof class_(); } catch {}
        U32[2] = is ? 1 : 0;
      };
    }
    case "static": {
      const value = place(import_), type = decode(import_.type);
      const isOptional = type.kind === OPTIONAL;
      out = writer(type);
      return () => {
        let v;
        if (isOptional) { try { v = value(); } catch (e) { if (!(e instanceof ReferenceError || e instanceof TypeError)) throw e; } } else v = value();
        out(v);
      };
    }
  }
  const { parameters, returns } = decode(import_.description).signature;
  const isCast = import_.kind === "cast";
  const readers = mapped(parameters, (type) => result({ ...type, live: isCast }));
  const count = readers.length;
  out = writer(returns);
  const act = isCast ? (a) => a[0] : action(import_);
  const { catch: catches, variadic } = import_;
  return () => {
    const args = new List(), after = new List();
    try {
      for (let i = 0; i < count; i++) push(args, readers[i](1 + 4 * i, after));
      if (variadic) {
        const last = args[--args.length];
        for (let i = 0; i < last.length; i++) push(args, last[i]);
      }
      out(act(args));
    } catch (error) {
      if (!catches) throw error;
      U32[2] = addError(error);
      return CAUGHT;
    } finally {
      unwind(after);
    }
    return RETURNED;
  };
};

// Returns a function that leaves a value in the first slots, for Rust to take.
const writer = (type) => {
  const { slots, write } = parameter(type);
  return (value) => {
    const out = new List();
    write(value, out, new List());
    for (let s = 0; s < slots.length; s++) (0, slots[s])(1 + s, out[s]);
  };
};

const imports = new List();
const splitName = (name, path) => {
  const parts = new List();
  for (let i = 0, start = 0; i <= name.length; i++) {
    if (i < name.length && name[i] !== ".") continue;
    push(parts, slice(name, start, i));
    start = i + 1;
  }
  for (let i = 0; i < parts.length; i++) if (!isIdentifier(parts[i])) return push(path, name);
  for (let i = 0; i < parts.length; i++) push(path, parts[i]);
};
const describeImport = (number) => {
  U32[2 * ARGUMENTS] = number;
  run(DESCRIBE_IMPORT);
  const import_ = parse(returnedText());
  // js-sys has names like `prototype.set.call`.
  if (import_.path) {
    const path = new List();
    for (let i = 0; i < import_.path.length; i++) splitName(import_.path[i], path);
    import_.path = path;
  }
  return import_;
};

// ---- Modules, which are functions here. Engines differ in how a program can supply modules, and one
// doesn't let it, so `import` and `export` are rewritten.

const moduleSources = new SafeMap();
const moduleExports = new SafeMap();
const moduleSource = (name, crate) => {
  const source = moduleSources.get(`${crate}\0${name}`);
  if (source === undefined) throw new Error(`there is no module "${name}"`);
  return source;
};
const loadModule = (name, crate) => evaluate(moduleSource(name, crate), crate, name);
const evaluate = (source, crate, name = "") => {
  const key = `${crate}\0${name || source}`;
  let result = moduleExports.get(key);
  if (!result) {
    result = create(null);
    moduleExports.set(key, result);
    const folder = name.split("/").slice(0, -1);
    const import_ = (specifier) => {
      if (!/^\.{0,2}\//.test(specifier)) throw new Error(`there is no module "${specifier}"`);
      const path = specifier.startsWith("/") ? [] : [...folder];
      for (const part of specifier.split("/")) {
        if (part === "..") path.pop();
        else if (part !== "." && part !== "") path.push(part);
      }
      const found = path.join("/");
      return loadModule(moduleSources.has(`${crate}\0/${found}`) ? `/${found}` : found, crate);
    };
    const export_ = (getters) => {
      for (const [name, get] of Object.entries(getters)) defineProperty(result, name, { get, enumerable: true });
    };
    const all = (other) => {
      for (const name of Object.keys(other)) {
        if (name !== "default" && !(name in result)) export_({ [name]: () => other[name] });
      }
    };
    try {
      new Function("$import", "$export", "$all", rewriteModule(source))(import_, export_, all);
    } catch (error) {
      moduleExports.delete(key);
      throw error;
    }
  }
  return result;
};

// Any letter that isn't ASCII counts as a part of a name, as `\p{ID_Start}` makes starting QuickJS slow.
const TOKEN = /\s+|\/\/.*|\/\*[^]*?\*\/|"(?:\\[^]|[^"\\])*"|'(?:\\[^]|[^'\\])*'|[A-Za-z$_#\x80-\uffff][\w$\x80-\uffff]*|\.?\d[\w.]*|=>|[^]/y;
const REGEXP = /\/(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\n[])+\/\w*/y;
// What comes before a `/` that starts a regular expression, instead of dividing.
const BEFORE_REGEXP = /^(?:[({[,;:=!&|?+\-*%<>~^]|=>|return|typeof|case|in|of|do|else|void|delete|throw|new|instanceof|yield|await)$/;

// Splits code into `{ text, at, depth }`, without the spaces and comments. A template is one token.
const tokenize = (source, at = 0, inTemplate = false) => {
  const tokens = [];
  const take = (expression) => {
    expression.lastIndex = at;
    return expression.exec(source)?.[0];
  };
  let depth = 0;
  while (at < source.length) {
    let text = source[at];
    if (text === "`") {
      const from = at++;
      while (at < source.length && source[at] !== "`") {
        if (source[at] === "\\") at += 2;
        else if (source.startsWith("${", at)) at = tokenize(source, at + 2, true).end + 1;
        else at++;
      }
      at++;
      tokens.push({ text: source.slice(from, at), at: from, depth });
      continue;
    }
    const last = tokens.at(-1)?.text;
    const regexp = text === "/" && !/[/*]/.test(source[at + 1]) && (last === undefined || BEFORE_REGEXP.test(last));
    text = (regexp && take(REGEXP)) || take(TOKEN);
    if (/^[)\]}]$/.test(text)) {
      if (inTemplate && depth === 0) break;
      depth--;
    }
    if (!/^(?:\s|\/\/|\/\*)/.test(text)) tokens.push({ text, at, depth });
    if (/^[([{]$/.test(text)) depth++;
    at += text.length;
  }
  tokens.end = at;
  return tokens;
};

const rewriteModule = (source) => {
  const tokens = tokenize(source);
  const getters = [], imported = [], edits = [];
  const export_ = (name, value) => getters.push(`${stringify(name)}: () => ${value}`);
  let i = 0;
  const text = () => tokens[i]?.text;
  const next = () => tokens[i++]?.text;
  const name = () => { const t = next(); return /^["']/.test(t) ? globalEval(t) : t; };
  // `{ a as b, c }`
  const list = () => {
    const names = [];
    for (i++; text() !== "}";) {
      const from = name();
      let to = from;
      if (text() === "as") { i++; to = name(); }
      names.push([from, to]);
      if (text() === ",") i++;
    }
    i++;
    return names;
  };
  const from = () => { if (text() === "from") i++; return next(); };
  const endStatement = () => {
    if (text() === "with") { i++; while (next() !== "}"); }
    if (text() === ";") i++;
  };
  const remove = (first) => {
    const until = tokens[i]?.at ?? source.length;
    // Keeps line numbers right.
    edits.push([tokens[first].at, until, source.slice(tokens[first].at, until).replace(/[^\n]+/g, " ") || " "]);
  };
  // The names that a pattern or a list of declarations declares.
  const declared = () => {
    const names = [];
    const pattern = () => {
      if (text() !== "{" && text() !== "[") return names.push(next());
      const depth = tokens[i++].depth;
      for (; tokens[i].depth !== depth; i++) {
        const { text: t } = tokens[i], after = tokens[i + 1].text, before = tokens[i - 1].text;
        if (/^[A-Za-z$_\x80-\uffff]/.test(t) && /^[,}\]=]$/.test(after) && /^[,{[:.]$/.test(before)) names.push(t);
      }
      i++;
    };
    const { depth } = tokens[i];
    for (;;) {
      pattern();
      // To the end of the value: a comma before another declaration, or the end of the statement.
      while (i < tokens.length) {
        const { text: t, at, depth: d } = tokens[i];
        if (d < depth || (d === depth && (t === "," || t === ";"))) break;
        const last = tokens[i - 1];
        const newLine = source.slice(last.at + last.text.length, at).includes("\n");
        if (d === depth && newLine && /^[A-Za-z$_#\x80-\uffff"'`\d@]/.test(t) && !/^(?:in|instanceof)$/.test(t)
          && !BEFORE_REGEXP.test(last.text)) break;
        i++;
      }
      if (text() !== ",") return names;
      i++;
    }
  };
  while (i < tokens.length) {
    const first = i, { text: word, depth } = tokens[i++];
    if (depth !== 0 || tokens[first - 1]?.text === ".") continue;
    if (word === "import" && text() !== "(" && text() !== ".") {
      if (/^["']/.test(text())) {
        imported.push(`$import(${next()});`);
      } else {
        const names = [];
        let namespace;
        for (; text() !== "from" || tokens[i + 1]?.text === "from"; ) {
          if (text() === "*") { i += 2; namespace = next(); }
          else if (text() === "{") names.push(...list());
          else if (text() === ",") i++;
          else names.push(["default", next()]);
        }
        const specifier = from();
        if (namespace) imported.push(`const ${namespace} = $import(${specifier});`);
        if (names.length > 0) {
          imported.push(`const { ${names.map(([a, b]) => `${stringify(a)}: ${b}`).join(", ")} } = $import(${specifier});`);
        }
      }
      endStatement();
      remove(first);
    } else if (word === "export") {
      const what = next();
      if (what === "{") {
        i--;
        const names = list();
        if (text() === "from") {
          const specifier = from();
          for (const [a, b] of names) export_(b, `$import(${specifier})[${stringify(a)}]`);
        } else for (const [a, b] of names) export_(b, a);
        endStatement();
        remove(first);
      } else if (what === "*") {
        if (text() === "as") {
          i++;
          const as = name();
          export_(as, `$import(${from()})`);
        } else imported.push(`$all($import(${from()}));`);
        endStatement();
        remove(first);
      } else if (what === "default") {
        let at = i;
        if (tokens[at].text === "async") at++;
        const declaration = /^(?:function|class)$/.test(tokens[at].text);
        if (tokens[at + 1]?.text === "*") at++;
        const declaredName = tokens[at + 1]?.text;
        if (declaration && /^[A-Za-z$_\x80-\uffff]/.test(declaredName) && declaredName !== "extends") {
          export_("default", declaredName);
          edits.push([tokens[first].at, tokens[i].at, ""]);
        } else {
          export_("default", "$default");
          edits.push([tokens[first].at, tokens[i].at, "const $default = "]);
        }
      } else {
        edits.push([tokens[first].at, tokens[i - 1].at, ""]);
        if (/^(?:const|let|var)$/.test(what)) for (const n of declared()) export_(n, n);
        else {
          if (what === "async") i++;
          if (text() === "*") i++;
          export_(text(), text());
        }
      }
    }
  }
  let code = "", at = 0;
  for (const [start, end, replacement] of edits) {
    code += source.slice(at, start) + replacement;
    at = end;
  }
  code += source.slice(at);
  return `"use strict"; $export({ ${getters.join(", ")} }); ${imported.join(" ")} ${code}`;
};

// ---- Exports, which are in the global object `wasm_bindgen`, as with `--target no-modules`.

const exports = create(null);
const starts = [];

const define = (namespace, name, value) => {
  let object = exports;
  for (const part of namespace) object = object[part] ??= {};
  object[name] = value;
};

const skip = Symbol("skip"); // passed to a constructor to only get an object
const pointers = new SafeWeakMap(); // from each object to what it is of: `[[class, pointer], ..]`

const makeClass = (info, crate) => {
  const parent = info.extends && [...classes.values()].findLast((c) => c.qualified === info.extends);
  const c = { info, crate, qualified: [...info.namespace, info.name].join("__"), parent, construct: null };
  const freeRust = (pointer, delayed) => {
    F64[1] = pointer;
    U32[4] = delayed ? 1 : 0;
    run(info.free);
  };
  c.free = freeRust;
  const constructor = function (args, self) {
    if (args.length > 0 && args[0] === skip) return;
    if (!c.construct) throw new Error(`cannot invoke \`new ${info.name}()\` directly`);
    const other = c.construct(args);
    // The Rust constructor returned an object of this class: its pointer moves to `self`.
    if (other instanceof c.class) {
      pointers.set(self, pointers.get(other));
      pointers.delete(other);
      finalizers.unregister(other);
      finalizers.register(self, pointers.get(self), self);
      live.add(pointers.get(self));
      return self;
    }
    return other;
  };
  const Parent = parent?.class;
  c.class = Parent
    ? { [info.name]: class extends Parent { constructor(...args) { super(skip); return constructor(args, this) ?? this; } } }[info.name]
    : { [info.name]: class { constructor(...args) { return constructor(args, this) ?? this; } } }[info.name];
  const own = (object) => {
    if (!(object instanceof c.class)) throw new Error(`expected instance of ${info.name}`);
    const all = pointers.get(object);
    if (!all) throw new Error("null pointer passed to rust");
    return all;
  };
  // Takes the pointer out of the object, which is then empty.
  const consume = (object, problem) => {
    const all = own(object);
    if (all[0][0] !== c) throw new TypeError(problem);
    pointers.delete(object);
    finalizers.unregister(object);
    live.delete(all);
    for (let i = 1; i < all.length; i++) all[i][0].free(all[i][1], true);
    return all[0][1];
  };
  c.consume = (object) => consume(object, `expected exact instance of ${info.name}; a wasm-bindgen descendant cannot be consumed by-value as its ancestor`);
  c.takeThis = (object) => {
    own(object);
    return (undo) => {
      const pointer = consume(object, `${info.name}: a \`self\`-by-value method cannot be invoked through subclass prototype dispatch`);
      push(undo, () => freeRust(pointer, true));
      return pointer;
    };
  };
  c.borrow = (object) => {
    const all = own(object);
    let i = 0;
    while (all[i][0] !== c) i++;
    return all[i][1];
  };
  c.unwrap = (value) => (value instanceof c.class && pointers.get(value)?.[0][0] === c ? consume(value) : 0);
  c.wrap = (pointer) => {
    const object = new c.class(skip);
    const all = listOf(listOf(c, pointer));
    for (let of = c; of.parent; of = of.parent) {
      F64[1] = pointer;
      run(of.info.upcast);
      pointer = F64[1];
      push(all, listOf(of.parent, pointer));
    }
    pointers.set(object, all);
    finalizers.register(object, all, object);
    live.add(all);
    return object;
  };
  const { prototype } = c.class;
  const method = (name, value) => defineProperty(prototype, name, { value, writable: true, configurable: true });
  method("free", function () { freeRust(consume(this, `${info.name}: free cannot be invoked through subclass prototype dispatch`), false); });
  if (Symbol.dispose) method(Symbol.dispose, prototype.free);
  const fields = info.fields.map((field) => {
    const type = decode(field.type);
    const getter = rustFunction(field.get, 1, { parameters: [], returns: type });
    const setter = field.set === undefined ? undefined
      : rustFunction(field.set, 1, { parameters: [type], returns: { kind: UNIT } });
    accessor(prototype, field.name, {
      get() { return getter(c.borrow(this), 0, []); },
      set: setter && function (v) { setter(c.borrow(this), 0, [v]); },
    });
    return field.name;
  });
  c.readable = fields;
  if (info.inspectable) {
    method("toJSON", function () {
      const copy = {};
      for (let i = 0; i < c.readable.length; i++) copy[c.readable[i]] = this[c.readable[i]];
      return copy;
    });
    method("toString", function () { return stringify(this); });
  }
  classes.set(info.key, c);
  if (!info.private) define(info.namespace, info.name, c.class);
};
// Adds to a property that may already have the other half.
const accessor = (object, name, { get, set }) => {
  const old = getOwnPropertyDescriptor(object, name) ?? {};
  defineProperty(object, name, { get: get ?? old.get, set: set ?? old.set, enumerable: false, configurable: true });
};
const freeAll = (all) => {
  live.delete(all);
  for (let i = 0; i < all.length; i++) all[i][0].free(all[i][1], true);
};
const live = new SafeSet();
const finalizers = new SafeRegistry(freeAll);

const makeFunction = (info) => {
  const { signature } = decode(info.description);
  const { name, field, kind, variadic } = info;
  let count = 0;
  for (let i = 0; i < signature.parameters.length; i++) {
    const { kind, of } = signature.parameters[i];
    if ((of ?? { kind }).kind !== ENGINE) count++;
  }
  const arrange = variadic ? (args) => {
    const list = new List();
    for (let i = 0; i < count - 1; i++) push(list, i < args.length ? args[i] : undefined);
    const more = args.length - (count - 1);
    push(list, toArray(more > 0 ? more : 0, (i) => args[count - 1 + i]));
    return list;
  } : same;
  const f = rustFunction(info.function, info.class && !info.static ? 1 : 0, signature);
  if (info.start !== "no") starts.push(() => f(0, 0, []));
  if (info.start === "private") return;
  const named = (g) => defineProperty(g, "name", { value: name, configurable: true });
  if (!info.class) {
    const g = kind === "this" ? function (...args) { 
      const all = listOf(this);
      if (all.length === 0) push(all, undefined);
      for (let i = 0; i < args.length; i++) push(all, args[i]);
      return f(0, 0, arrange(all));
     }
      : (...args) => f(0, 0, arrange(args));
    return define(info.namespace, name, named(g));
  }
  const c = classes.get(info.class);
  if (kind === "constructor") {
    c.construct = (args) => f(0, 0, arrange(args));
    return;
  }
  const target = info.static ? c.class : c.class.prototype;
  const receiver = info.static ? () => 0 : info.consumed ? c.takeThis : c.borrow;
  const g = function (...args) { return f(receiver(this), 0, arrange(args)); };
  if (kind === "get") {
    accessor(target, field, { get: g });
    if (!info.static) c.readable.push(field);
  } else if (kind === "set") accessor(target, field, { set: g });
  else defineProperty(target, name, { value: named(g), writable: true, configurable: true });
};

const makeEnum = ({ name, namespace, signed, variants, private: hidden }) => {
  if (hidden) return;
  const e = {};
  for (const variant of variants) {
    const value = signed ? variant.value | 0 : variant.value;
    e[variant.name] = value;
    e[value] = variant.name;
  }
  define(namespace, name, Object.freeze(e));
};

const start = () => {
  engine = U32[2];
  run(DESCRIBE_EXPORTS);
  const programs = parse(returnedText());
  for (const { crate, stringEnums: enums, modules: sources } of programs) {
    for (const { name, module, values } of enums) stringEnums.set(`${name}\0${crate}\0${module}`, values);
    for (const { name, source } of sources) moduleSources.set(`${crate}\0${name}`, source);
  }
  // A class comes after the one it extends.
  let left = programs.flatMap(({ crate, classes }) => classes.map((info) => [info, crate]));
  while (left.length > 0) {
    const names = new Set(left.map(([info]) => [...info.namespace, info.name].join("__")));
    const ready = left.filter(([info]) => !names.has(info.extends));
    for (const [info, crate] of ready) makeClass(info, crate);
    left = left.filter((one) => !ready.includes(one));
  }
  for (const program of programs) {
    program.enums.forEach(makeEnum);
    program.functions.forEach(makeFunction);
  }
  defineProperty(global, "wasm_bindgen", { value: exports, writable: true, configurable: true });
  for (const f of starts) f();
};

// ---- The console.

const show = (v) => {
  if (typeof v === "string") return v;
  if (typeof v === "object" && v !== null && !(v instanceof Error)) {
    try { const json = stringify(v); if (json !== undefined) return json; } catch {}
  }
  try { return v instanceof Error && v.stack ? `${v}\n${v.stack}` : String(v); } catch { return "[object]"; }
};
const log = (...args) => {
  let line = "";
  for (let i = 0; i < args.length; i++) line += (i ? " " : "") + show(args[i]);
  store(line);
  const pointer = F64[ARGUMENTS], length = F64[ARGUMENTS + 1];
  run(PRINT);
  free(pointer, length, 1);
};
// V8 has one, but it prints nowhere.
defineProperty(global, "console", {
  value: { log, info: log, debug: log, warn: log, error: log },
  writable: true, configurable: true, enumerable: false,
});

// ----

const stop = () => {
  states.forEach((state) => { if (state.a !== 0) destroy(state); });
  live.forEach(freeAll);
};

return (what, value) => {
  try {
    if (what >= 0) {
      U32[0] = (imports[what] ??= bind(describeImport(what)))() ?? RETURNED;
      return;
    } else {
      switch (what) {
        case CLONE: U32[2] = add(get(U32[2])); break;
        case DROP: drop(U32[2]); break;
        case COMPLETED: case FAILED:
          U32[2] = add(value);
          U32[4] = what === FAILED ? 1 : 0;
          break;
        case START: start(); break;
        case STOP: stop(); break;
      }
    }
    U32[0] = RETURNED;
  } catch (error) {
    const panic = typeof error === "object" && error !== null ? panics.get(error) : undefined;
    if (panic !== undefined) {
      panics.delete(error);
      U32[2] = panic;
      U32[0] = PANICKED;
    } else {
      U32[2] = addError(error);
      U32[0] = THREW;
    }
  }
};
})
