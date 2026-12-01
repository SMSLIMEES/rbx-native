// Script checking and formatting for the script editor.
//
// Luau's own type checker (luau-lang/luau 0.746, Analysis, built for
// WebAssembly by packaging/luau-wasm) runs in a Web Worker: reading Roblox's
// whole API takes it a second or so, and the page stays usable meanwhile.
// Lua 5.5's parser (lua.org 5.5.1, same build) checks plain Lua scripts on
// the page itself: it only compiles them, in milliseconds. StyLua formats
// on the page, loaded the first time it is asked to.
//
// Everything is fetched here, on the page, and handed to the worker: the
// worker requests nothing itself (a WebView's request hook, which serves
// the app's files on Android, might not see a worker's requests).
//
// The wasm module calls `rbxHost.luau*` / `rbxHost.lua*` (see
// `crates/rbx_explorer/src/web/luau.rs`) and hears back through
// `rbx_luau_*` / `rbx_lua_result`.

const BASE = new URL("./pkg/luau/", import.meta.url);

// Opens one of the checker modules (luau-check.wasm, lua-check.wasm): a
// WASI "reactor" with a few C functions taking strings as (pointer,
// length), see packaging/luau-wasm/luau_check.cpp. The little of WASI they
// use (output, the clock) is provided here. Runs in the worker too, from
// its source text.
async function openChecker(bytes) {
  let memory = null;
  const u8 = () => new Uint8Array(memory.buffer);
  const dv = () => new DataView(memory.buffer);
  let line = "";
  const ENOSYS = 52, EBADF = 8;
  const wasi = {
    fd_write(fd, iovs, count, written) {
      let n = 0;
      for (let i = 0; i < count; i++) {
        const at = dv().getUint32(iovs + i * 8, true), len = dv().getUint32(iovs + i * 8 + 4, true);
        line += new TextDecoder().decode(u8().subarray(at, at + len));
        n += len;
      }
      const parts = line.split("\n");
      line = parts.pop();
      for (const part of parts) console.warn("[checker]", part);
      dv().setUint32(written, n, true);
      return 0;
    },
    clock_time_get(id, precision, out) {
      const ns = BigInt(Math.round((id === 0 ? Date.now() : performance.now()) * 1e6));
      dv().setBigUint64(out, ns, true);
      return 0;
    },
    environ_sizes_get(count, size) { dv().setUint32(count, 0, true); dv().setUint32(size, 0, true); return 0; },
    environ_get() { return 0; },
    args_sizes_get(count, size) { dv().setUint32(count, 0, true); dv().setUint32(size, 0, true); return 0; },
    args_get() { return 0; },
    random_get(at, len) { crypto.getRandomValues(u8().subarray(at, at + len)); return 0; },
    proc_exit(code) { throw new Error("checker exited (" + code + ")"); },
    fd_prestat_get() { return EBADF; },
    fd_fdstat_get() { return EBADF; },
    fd_close() { return EBADF; },
    fd_seek() { return EBADF; },
    fd_pread() { return EBADF; },
    fd_read() { return EBADF; },
  };
  const module = await WebAssembly.compile(bytes);
  const imports = { wasi_snapshot_preview1: {} };
  for (const i of WebAssembly.Module.imports(module)) {
    if (i.kind !== "function") continue;
    imports[i.module] ??= {};
    imports[i.module][i.name] = (i.module === "wasi_snapshot_preview1" && wasi[i.name]) || (() => ENOSYS);
  }
  const instance = await WebAssembly.instantiate(module, imports);
  const x = instance.exports;
  memory = x.memory;
  x._initialize?.();
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  // Calls `name` with the strings as (pointer, length) pairs and the
  // numbers as they are; returns [ok, the module's output].
  function call(name, ...args) {
    const flat = [], owned = [];
    for (const arg of args) {
      if (typeof arg === "string") {
        const data = encoder.encode(arg);
        const at = x.rbx_alloc(data.length);
        u8().set(data, at);
        owned.push(at);
        flat.push(at, data.length);
      } else flat.push(arg);
    }
    try {
      const ok = x[name](...flat);
      const out = decoder.decode(u8().subarray(x.rbx_out_ptr(), x.rbx_out_ptr() + x.rbx_out_len()));
      return [ok !== 0, out];
    } finally {
      for (const at of owned) x.rbx_free(at);
    }
  }
  return { call, memory: () => memory.buffer.byteLength };
}

// The worker's own code, run from a blob.
const WORKER = `
${openChecker.toString()}
let luau = null;
const envs = new Set();
const modules = new Map();

function must([ok, out]) {
  if (!ok) throw new Error(out);
  return out;
}

function setModule(m) {
  if (!envs.has(m.env)) {
    must(luau.call("rbx_add_definition", m.env + "_defs", m.envDefs, m.env));
    envs.add(m.env);
  }
  const key = m.env + "\\u0000" + m.kind + "\\u0000" + m.source;
  if (modules.get(m.name) !== key) {
    must(luau.call("rbx_set_module", m.name, m.source, m.kind === "module" ? 1 : 0, m.env));
    modules.set(m.name, key);
  }
}

onmessage = async (event) => {
  const m = event.data;
  try {
    if (m.type === "init") {
      luau = await openChecker(m.wasm);
      const started = performance.now();
      // Nonstrict unless a script says otherwise; the classic solver.
      const version = must(luau.call("rbx_init", 0, 1));
      must(luau.call("rbx_add_definition", "roblox", m.defs, ""));
      const meta = JSON.parse(m.defs.slice(0, m.defs.indexOf("\\n")).replace("--#METADATA#", ""));
      const classes = [...m.defs.matchAll(/^declare extern type (\\w+)/gm)].map((x) => x[1]);
      const declared = new Set(classes);
      postMessage({
        type: "ready",
        ms: Math.round(performance.now() - started),
        version,
        known: JSON.stringify({
          classes,
          services: meta.SERVICES.filter((c) => declared.has(c)),
          creatable: meta.CREATABLE_INSTANCES.filter((c) => declared.has(c)),
        }),
      });
    } else if (m.type === "place") {
      must(luau.call("rbx_add_definition", "place" + m.generation, m.defs, ""));
      postMessage({ type: "place", generation: m.generation, ok: true });
    } else if (m.type === "check") {
      for (const module of m.modules) setModule(module);
      setModule(m);
      postMessage({ type: "result", seq: m.seq, diagnostics: must(luau.call("rbx_check", m.name)) });
    }
  } catch (error) {
    postMessage({ type: "error", seq: m.seq ?? 0, what: m.type, message: String(error && error.message || error) });
  }
};
`;

let app = null;
let worker = null;
let starting = false;
let stylua = null;
let lua = null;
// One check at a time in the worker: a slow phone checking a long script
// could otherwise fall behind the typing, with checks queueing up and the
// CPU never resting. While one runs, only the newest request waits; the
// older ones' answers would be dropped anyway (the page keeps the newest).
let checking = false;
let nextCheck = null;

function sendCheck(m) {
  checking = true;
  worker.postMessage(m);
}

function checkDone() {
  checking = false;
  if (nextCheck && worker) {
    const m = nextCheck;
    nextCheck = null;
    sendCheck(m);
  }
}

async function bytes(name) {
  const response = await fetch(new URL(name, BASE));
  if (!response.ok) throw new Error(name + ": " + response.status);
  return response.arrayBuffer();
}

async function text(name) {
  return new TextDecoder().decode(await bytes(name));
}

function start() {
  if (worker || starting) return;
  starting = true;
  app.rbx_luau_status("loading", "");
  (async () => {
    const [wasm, defs] = await Promise.all([bytes("luau-check.wasm"), text("roblox.d.luau")]);
    const url = URL.createObjectURL(new Blob([WORKER], { type: "text/javascript" }));
    worker = new Worker(url, { type: "module" });
    URL.revokeObjectURL(url);
    worker.onmessage = (event) => {
      const m = event.data;
      if (m.type === "ready") app.rbx_luau_status("ready", m.known + "\n" + m.version + "\n" + m.ms);
      else if (m.type === "result") {
        checkDone();
        app.rbx_luau_result(m.seq, m.diagnostics);
      }
      else if (m.type === "place") app.rbx_luau_status("place", String(m.generation));
      else if (m.type === "error") {
        if (m.what === "init") fail(m.message);
        else {
          if (m.what === "check") checkDone();
          app.rbx_luau_status("error", m.what + ": " + m.message);
        }
      }
    };
    worker.onerror = (event) => fail(event.message || "worker error");
    worker.postMessage({ type: "init", wasm, defs }, [wasm]);
  })().catch((error) => fail(String(error && error.message || error)));
}

function fail(message) {
  starting = false;
  worker?.terminate();
  worker = null;
  checking = false;
  nextCheck = null;
  app.rbx_luau_status("failed", message);
}

// Lua 5.5's parser, opened once.
function luaChecker() {
  lua ??= bytes("lua-check.wasm").then(openChecker);
  return lua;
}

async function luaCheck(seq, source) {
  await null; // (as in `format`)
  let checker;
  try {
    checker = await luaChecker();
  } catch (error) {
    lua = null;
    app.rbx_lua_result(seq, "failed", String(error && error.message || error));
    return;
  }
  const [ok, message] = checker.call("rbx_syntax", source);
  app.rbx_lua_result(seq, ok ? "ok" : "error", ok ? checker.call("rbx_version")[1] : message);
}

async function format(seq, source, dialect) {
  // Answer later, never from inside the call: the wasm module is still in
  // the `luauFormat` call and would not take an answer then (once StyLua is
  // loaded nothing below waits).
  await null;
  try {
    if (!stylua) {
      const module = await import(new URL("stylua.js", BASE));
      await module.default({ module_or_path: await bytes("stylua_lib_bg.wasm") });
      stylua = module;
    }
    const config = stylua.Config.new();
    // (StyLua knows Lua up to 5.4: 5.5's `global` declarations are new.)
    config.syntax = dialect === "lua55" ? stylua.LuaVersion.Lua54 : stylua.LuaVersion.Luau;
    config.indent_type = stylua.IndentType.Tabs;
    config.indent_width = 4;
    config.column_width = 120;
    const out = stylua.formatCode(source, config, undefined, stylua.OutputVerification.None);
    app.rbx_formatted(seq, true, out);
  } catch (error) {
    app.rbx_formatted(seq, false, String(error && error.message || error));
  }
}

/** Adds the `luau*` calls to `host` (window.rbxHost). */
export function install(host, appModule) {
  app = appModule;
  Object.assign(host, {
    luauStart: start,
    luauPlace(generation, defs) {
      worker?.postMessage({ type: "place", generation, defs });
    },
    luauCheck(request) {
      if (!worker) return false;
      const m = JSON.parse(request);
      m.type = "check";
      if (checking) nextCheck = m;
      else sendCheck(m);
      return true;
    },
    luauStop() {
      worker?.terminate();
      worker = null;
      starting = false;
      checking = false;
      nextCheck = null;
    },
    luauFormat(seq, source, dialect) {
      format(seq, source, dialect);
    },
    luaCheck(seq, source) {
      luaCheck(seq, source);
    },
  });
}
