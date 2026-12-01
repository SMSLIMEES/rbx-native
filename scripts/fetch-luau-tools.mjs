#!/usr/bin/env node
// Fetches the script tools RobloxExplorer runs next to its own wasm, into
// the directory given (crates/rbx_explorer/web/pkg/luau by default):
//
//   * Luau's type checker, `@luau-rs/luau` (MIT; a Rust port of Luau's
//     Analysis built for WebAssembly), for type errors as you type;
//   * Roblox's API as Luau type definitions, from luau-lsp (MIT), so the
//     checker knows Instance, CFrame, Enum and every service;
//   * StyLua (MPL-2.0, unmodified), to format a script.
//
// Every download is pinned and checked against its hash, and kept in a
// cache (target/luau-tools, or $RBX_TOOLS_CACHE) so a rebuild needs no
// network. Needs Node 18+ and nothing from npm.
//
//   node scripts/fetch-luau-tools.mjs [out-dir]

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const out = resolve(process.argv[2] ?? join(root, "crates/rbx_explorer/web/pkg/luau"));
const cache = resolve(process.env.RBX_TOOLS_CACHE ?? join(root, "target/luau-tools"));

const PACKAGES = {
  analysis: {
    url: "https://registry.npmjs.org/@luau-rs/luau/-/luau-0.739.0.tgz",
    integrity:
      "sha512-PWYn0W9IrN3w6i98jqXbw9sVMz11fjJ3GG9tWy2cTIk5wcc3C2TjyITXpYvindVmU/fHUvNqylAS8WJ38bUJjQ==",
  },
  stylua: {
    url: "https://registry.npmjs.org/@johnnymorganz/stylua/-/stylua-2.6.0.tgz",
    integrity:
      "sha512-bFQLC8ovN43927kYSJ0SXHtPMnL/6YeM9f+buaTQ0nGDRFy5XsdsTxfyMQPm2Sm6chwfI29rXT6WQQ/Z/lmWPQ==",
  },
};

// Roblox's API for scripts without special permissions ("None" security).
const DEFS_COMMIT = "0de6a18a0259de9596264e925c1bb4e12ad754e8";
const DEFS_PATH = "scripts/globalTypes.None.d.luau";
const DEFS_SHA256 = "8aba2dc66d16a620e5dd286129c7cbe45608a5690befa2310d0b8f5b917dc7d3";
const DEFS_URLS = [
  `https://raw.githubusercontent.com/JohnnyMorganz/luau-lsp/${DEFS_COMMIT}/${DEFS_PATH}`,
  `https://api.github.com/repos/JohnnyMorganz/luau-lsp/contents/${DEFS_PATH}?ref=${DEFS_COMMIT}`,
];

async function download(urls, check, name) {
  const cached = join(cache, name);
  if (existsSync(cached)) {
    const bytes = readFileSync(cached);
    if (check(bytes)) return bytes;
  }
  let last = null;
  for (const url of urls) {
    try {
      const headers = { "user-agent": "rbx-native-build", accept: "application/vnd.github.raw" };
      if (url.includes("api.github.com") && process.env.GITHUB_TOKEN) {
        headers.authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
      }
      const response = await fetch(url, { headers });
      if (!response.ok) throw new Error(`${response.status} ${response.statusText}`);
      const bytes = Buffer.from(await response.arrayBuffer());
      if (!check(bytes)) throw new Error("hash mismatch");
      mkdirSync(cache, { recursive: true });
      writeFileSync(cached, bytes);
      return bytes;
    } catch (error) {
      last = new Error(`${url}: ${error.message}`);
    }
  }
  throw last;
}

function integrityOk(integrity) {
  const [algorithm, digest] = integrity.split("-");
  return (bytes) => createHash(algorithm).update(bytes).digest("base64") === digest;
}

/** The files of a .tgz, by path without npm's `package/` prefix. */
function untar(tgz) {
  const tar = gunzipSync(tgz);
  const files = new Map();
  let at = 0;
  let longName = null;
  while (at + 512 <= tar.length) {
    const header = tar.subarray(at, at + 512);
    if (header.every((b) => b === 0)) break;
    const field = (from, to) => header.subarray(from, to).toString("utf8").replace(/\0.*$/s, "");
    const size = parseInt(field(124, 136).trim() || "0", 8);
    const type = String.fromCharCode(header[156] || 48);
    const prefix = field(345, 500);
    let name = longName ?? (prefix ? `${prefix}/${field(0, 100)}` : field(0, 100));
    longName = null;
    const body = tar.subarray(at + 512, at + 512 + size);
    if (type === "L") longName = body.toString("utf8").replace(/\0.*$/s, "");
    else if (type === "0" || type === "\0") files.set(name.replace(/^package\//, ""), Buffer.from(body));
    at += 512 + Math.ceil(size / 512) * 512;
  }
  return files;
}

function leb(bytes, at) {
  let value = 0;
  let shift = 0;
  for (;;) {
    const byte = bytes[at++];
    value += (byte & 0x7f) * 2 ** shift;
    shift += 7;
    if (byte < 0x80) return [value, at];
  }
}

/**
 * Raises one of Luau's fast ints in the analysis module. luau-lsp needs
 * `LuauTarjanChildLimit` at 15000 to load Roblox's definitions ("code is
 * too complex" otherwise) and sets it at startup; this build has no way to
 * set flags, so the default stored in its data section is changed instead:
 * the flag is a static `{ name: &str, value: i32, default: i32 }`.
 */
function patchFastInt(wasm, name, from, to) {
  let at = 8;
  let data = null;
  while (at < wasm.length) {
    const id = wasm[at];
    const [size, body] = leb(wasm, at + 1);
    if (id === 11) data = body;
    at = body + size;
  }
  if (data === null) throw new Error("no data section");
  const [count, first] = leb(wasm, data);
  const segments = [];
  at = first;
  for (let i = 0; i < count; i++) {
    const [flags, next] = leb(wasm, at);
    if (flags !== 0 || wasm[next] !== 0x41) throw new Error("unexpected data segment");
    const [offset, end] = leb(wasm, next + 1);
    const [size, body] = leb(wasm, end + 1);
    segments.push({ offset, body, size });
    at = body + size;
  }
  const memoryOf = (file) => {
    const segment = segments.find((s) => file >= s.body && file < s.body + s.size);
    return segment ? segment.offset + file - segment.body : null;
  };
  const needle = Buffer.from(name);
  let hits = 0;
  for (let found = wasm.indexOf(needle); found !== -1; found = wasm.indexOf(needle, found + 1)) {
    const address = memoryOf(found);
    if (address === null) continue;
    const key = Buffer.alloc(8);
    key.writeUInt32LE(address, 0);
    key.writeUInt32LE(needle.length, 4);
    for (let ref = wasm.indexOf(key); ref !== -1; ref = wasm.indexOf(key, ref + 1)) {
      if (wasm.readInt32LE(ref + 8) === from && wasm.readInt32LE(ref + 12) === from) {
        wasm.writeInt32LE(to, ref + 8);
        wasm.writeInt32LE(to, ref + 12);
        hits++;
      }
    }
  }
  if (hits !== 1) throw new Error(`${name}: expected one flag record, found ${hits}`);
}

/**
 * Roblox's definitions plus what the editor's rewrites call (see
 * crates/rbx_explorer/src/typecheck.rs): `_I.Part(0)` for
 * `Instance.new("Part")`, so it gets its exact type the way luau-lsp's
 * built-in rule gives it.
 */
function roblox(defs) {
  const text = defs.toString("utf8");
  const meta = JSON.parse(text.slice(0, text.indexOf("\n")).replace("--#METADATA#", ""));
  const declared = new Set([...text.matchAll(/^declare extern type (\w+)/gm)].map((m) => m[1]));
  const creatable = meta.CREATABLE_INSTANCES.filter((c) => declared.has(c));
  const entries = [...new Set(creatable)].map((c) => `\t${c}: (number, Instance?) -> ${c},`);
  // (`_S`, for GetService, comes with the open place: its services have
  // the place's own types.)
  return `${text}\n-- RobloxExplorer: the target of Instance.new rewrites.\ndeclare _I: {\n${entries.join("\n")}\n}\n`;
}

const analysis = untar(
  await download([PACKAGES.analysis.url], integrityOk(PACKAGES.analysis.integrity), "luau-0.739.0.tgz"),
);
const stylua = untar(
  await download([PACKAGES.stylua.url], integrityOk(PACKAGES.stylua.integrity), "stylua-2.6.0.tgz"),
);
const defs = await download(
  DEFS_URLS,
  (bytes) => createHash("sha256").update(bytes).digest("hex") === DEFS_SHA256,
  "globalTypes.None.d.luau",
);

mkdirSync(out, { recursive: true });
const glue = [...analysis.keys()].find((path) => /^dist\/luau_analysis_wasm-[\w-]+\.js$/.test(path));
if (!glue) throw new Error("analysis glue not found");
// The worker hands the module its bytes (`globalThis.__luauWasm`): it
// fetches nothing itself, which a WebView's request hook might not see.
const LOADER = 'loadWasmModule(false, new URL("luau_analysis_wasm_bg.wasm", import.meta.url), null, imports)';
const glueText = analysis.get(glue).toString("utf8");
if (glueText.split(LOADER).length !== 2) throw new Error("analysis glue: wasm loader not found");
writeFileSync(
  join(out, "analysis.js"),
  glueText.replace(LOADER, "WebAssembly.instantiate(globalThis.__luauWasm, imports).then((r) => r.instance)"),
);
const wasm = Buffer.from(analysis.get("dist/luau_analysis_wasm_bg.wasm"));
patchFastInt(wasm, "LuauTarjanChildLimit", 10000, 15000);
writeFileSync(join(out, "luau_analysis_wasm_bg.wasm"), wasm);
writeFileSync(join(out, "roblox.d.luau"), roblox(defs));
writeFileSync(join(out, "stylua.js"), stylua.get("stylua_lib_web.js"));
writeFileSync(join(out, "stylua_lib_bg.wasm"), stylua.get("stylua_lib_bg.wasm"));
writeFileSync(
  join(out, "NOTICE.txt"),
  [
    "Luau type checker: @luau-rs/luau 0.739.0, MIT (luau-rs contributors, Roblox Corporation, Lua.org).",
    `Roblox API definitions: luau-lsp ${DEFS_COMMIT}, MIT (JohnnyMorganz).`,
    "Formatter: StyLua 2.6.0 (@johnnymorganz/stylua), MPL-2.0, unmodified: https://github.com/JohnnyMorganz/StyLua",
    "",
    "--- @luau-rs/luau LICENSE ---",
    analysis.get("LICENSE")?.toString("utf8") ?? "",
  ].join("\n"),
);
console.log(`luau tools in ${out}`);
