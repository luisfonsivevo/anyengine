// Runs once in every new environment. Installs `console` and returns `encode`, which turns
// a value into tagged text. Doing this in JavaScript keeps the engine backends tiny and
// makes them all agree. It captures what it needs, as scripts may alter the built-ins.
(() => {
  const { __anyengine_print: print, String, Error, Object: { is, defineProperty }, JSON: { stringify } } = globalThis;
  delete globalThis.__anyengine_print;
  // Engines disagree on how to convert unpaired surrogates to UTF-8, so remove them here.
  const wellFormed = Function.prototype.call.bind(String.prototype.toWellFormed);

  const show = (v) => {
    if (typeof v === "object" && v !== null && !(v instanceof Error)) {
      try { const json = stringify(v); if (json !== undefined) return json; } catch {}
    }
    try { return String(v); } catch { return "[object]"; }
  };
  const log = (...args) => {
    let line = "";
    for (let i = 0; i < args.length; i++) line += (i ? " " : "") + show(args[i]);
    print(wellFormed(line));
  };
  defineProperty(globalThis, "console", {
    value: { log, info: log, debug: log, warn: log, error: log },
    writable: true, configurable: true, enumerable: false,
  });

  const encodeError = (v) => {
    if (typeof v !== "object" || v === null) return "e\0\0" + show(v);
    let name = "Error", stack = "", message = "";
    try { name = String(v.constructor?.name || v.name || name); } catch {}
    try { if (typeof v.stack === "string") stack = v.stack; } catch {}
    try { message = String(v.message ?? ""); } catch {}
    return "e" + name + "\0" + stack + "\0" + message;
  };
  const encode = (isError, v) => {
    if (isError) return encodeError(v);
    switch (typeof v) {
      case "undefined": return "u";
      case "boolean": return "b" + v;
      case "number": return is(v, -0) ? "n-0" : "n" + v;
      case "bigint": return "i" + v;
      case "string": return "s" + v;
    }
    if (v === null) return "z";
    if (typeof v === "object") {
      try { const json = stringify(v); if (json !== undefined) return "j" + json; } catch {}
    }
    return "o" + show(v);
  };
  return (isError, v) => wellFormed(encode(isError, v));
})()
