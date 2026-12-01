// Luau type checking and formatting for the script editor.
//
// The type checker (@luau-rs/luau, Luau's own Analysis built for
// WebAssembly) runs in a Web Worker: reading Roblox's whole API takes it
// seconds, and the page stays usable meanwhile. StyLua formats on the page
// itself, loaded the first time it is asked to.
//
// Everything is fetched here, on the page, and handed to the worker: the
// worker requests nothing itself (a WebView's request hook, which serves
// the app's files on Android, might not see a worker's requests).
//
// The wasm module calls `rbxHost.luau*` (see `crates/rbx_explorer/src/web/
// luau.rs`) and hears back through `rbx_luau_*`.

const BASE = new URL("./pkg/luau/", import.meta.url);

// The worker's own code, run from a blob.
const WORKER = `
let analysis = null;
const envs = new Set();
const modules = new Map();

function diag(d) {
  return {
    l: d.location.begin.line, c: d.location.begin.column,
    el: d.location.end.line, ec: d.location.end.column,
    s: d.severity, k: d.kind, code: d.code, m: d.message,
  };
}

function setModule(m) {
  if (!envs.has(m.env)) {
    analysis.addDefinition(m.env + "_defs", m.envDefs, m.env);
    envs.add(m.env);
  }
  const key = m.env + "\\u0000" + m.kind + "\\u0000" + m.source;
  if (modules.get(m.name) !== key) {
    analysis.setModule(m.name, m.source, m.kind, m.env);
    modules.set(m.name, key);
  }
}

onmessage = async (event) => {
  const m = event.data;
  try {
    if (m.type === "init") {
      globalThis.__luauWasm = m.wasm;
      const url = URL.createObjectURL(new Blob([m.glue], { type: "text/javascript" }));
      const { WasmAnalysis } = await import(url);
      URL.revokeObjectURL(url);
      const started = performance.now();
      analysis = new WasmAnalysis("nonstrict", true, [], undefined, undefined);
      analysis.addDefinition("roblox", m.defs);
      const meta = JSON.parse(m.defs.slice(0, m.defs.indexOf("\\n")).replace("--#METADATA#", ""));
      const classes = [...m.defs.matchAll(/^declare extern type (\\w+)/gm)].map((x) => x[1]);
      const declared = new Set(classes);
      postMessage({
        type: "ready",
        ms: Math.round(performance.now() - started),
        known: JSON.stringify({
          classes,
          services: meta.SERVICES.filter((c) => declared.has(c)),
          creatable: meta.CREATABLE_INSTANCES.filter((c) => declared.has(c)),
        }),
      });
    } else if (m.type === "place") {
      analysis.addDefinition("place" + m.generation, m.defs);
      postMessage({ type: "place", generation: m.generation, ok: true });
    } else if (m.type === "check") {
      for (const module of m.modules) setModule(module);
      setModule(m);
      const result = analysis.check(m.name);
      const list = result.diagnostics.filter((d) => d.module === m.name).map(diag);
      postMessage({ type: "result", seq: m.seq, diagnostics: JSON.stringify(list) });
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
    const [glue, wasm, defs] = await Promise.all([text("analysis.js"), bytes("luau_analysis_wasm_bg.wasm"), text("roblox.d.luau")]);
    const url = URL.createObjectURL(new Blob([WORKER], { type: "text/javascript" }));
    worker = new Worker(url, { type: "module" });
    URL.revokeObjectURL(url);
    worker.onmessage = (event) => {
      const m = event.data;
      if (m.type === "ready") app.rbx_luau_status("ready", m.known + "\n" + m.ms);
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
    worker.postMessage({ type: "init", glue, wasm, defs }, [wasm]);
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

async function format(seq, source) {
  try {
    if (!stylua) {
      const module = await import(new URL("stylua.js", BASE));
      await module.default({ module_or_path: await bytes("stylua_lib_bg.wasm") });
      stylua = module;
    }
    const config = stylua.Config.new();
    config.syntax = stylua.LuaVersion.Luau;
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
    luauFormat(seq, source) {
      format(seq, source);
    },
  });
}
