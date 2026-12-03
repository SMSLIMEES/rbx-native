#!/usr/bin/env node
// Puts the script tools RobloxExplorer runs next to its own wasm into the
// directory given (crates/rbx_explorer/web/pkg/luau by default):
//
//   * Luau's type checker (luau-lang/luau 0.746, MIT) and Lua 5.5.1's
//     parser (lua.org, MIT), built for WebAssembly from the official
//     sources by packaging/luau-wasm/build.sh: taken from its output
//     ($LUAU_WASM_DIR, default target/luau-wasm/out), built there first if
//     it is missing and $WASI_SDK_PATH points at a wasi-sdk;
//   * Roblox's API as Luau type definitions, from luau-lsp (MIT), so the
//     checker knows Instance, CFrame, Enum and every service;
//   * StyLua (MPL-2.0, unmodified), to format a script.
//
// Every download is pinned and checked against its hash, and kept in a
// cache (target/luau-tools, or $RBX_TOOLS_CACHE) so a rebuild needs no
// network. Needs Node 18+ and nothing from npm.
//
//   node scripts/fetch-luau-tools.mjs [out-dir]

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const out = resolve(process.argv[2] ?? join(root, "crates/rbx_explorer/web/pkg/luau"));
const cache = resolve(process.env.RBX_TOOLS_CACHE ?? join(root, "target/luau-tools"));
const checkers = resolve(process.env.LUAU_WASM_DIR ?? join(root, "target/luau-wasm/out"));
const CHECKER_FILES = ["luau-check.wasm", "lua-check.wasm", "LICENSE-luau.txt", "LICENSE-lua.txt"];

const PACKAGES = {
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

// The checkers: built by packaging/luau-wasm/build.sh (CI's luau-wasm
// workflow hands its output over), or here if a wasi-sdk is at hand.
if (!CHECKER_FILES.every((file) => existsSync(join(checkers, file)))) {
  if (!process.env.WASI_SDK_PATH && !process.env.CXX) {
    throw new Error(
      `${checkers} lacks the checkers (${CHECKER_FILES.join(", ")}): build them with ` +
        "packaging/luau-wasm/build.sh (needs wasi-sdk 33+, WASI_SDK_PATH=...), or set LUAU_WASM_DIR",
    );
  }
  execFileSync("bash", [join(root, "packaging/luau-wasm/build.sh"), checkers], { stdio: "inherit" });
}
const stylua = untar(
  await download([PACKAGES.stylua.url], integrityOk(PACKAGES.stylua.integrity), "stylua-2.6.0.tgz"),
);
const defs = await download(
  DEFS_URLS,
  (bytes) => createHash("sha256").update(bytes).digest("hex") === DEFS_SHA256,
  "globalTypes.None.d.luau",
);

mkdirSync(out, { recursive: true });
// What earlier builds put here (the @luau-rs/luau checker).
for (const old of ["analysis.js", "luau_analysis_wasm_bg.wasm"]) rmSync(join(out, old), { force: true });
for (const file of CHECKER_FILES) copyFileSync(join(checkers, file), join(out, file));
const luauWasm = readFileSync(join(out, "luau-check.wasm"));
if (luauWasm.length < 1_000_000 || luauWasm.readUInt32LE(0) !== 0x6d736100) {
  throw new Error("luau-check.wasm does not look like a checker build");
}
writeFileSync(join(out, "roblox.d.luau"), roblox(defs));
writeFileSync(join(out, "stylua.js"), stylua.get("stylua_lib_web.js"));
writeFileSync(join(out, "stylua_lib_bg.wasm"), stylua.get("stylua_lib_bg.wasm"));
writeFileSync(
  join(out, "NOTICE.txt"),
  [
    "Luau type checker: Luau 0.746 (https://github.com/luau-lang/luau), MIT, built for WebAssembly unmodified",
    "  but for the glue in packaging/luau-wasm/luau_check.cpp. Licence: LICENSE-luau.txt.",
    "Lua syntax checking: Lua 5.5.1 (https://www.lua.org), MIT, built for WebAssembly unmodified",
    "  but for the glue in packaging/luau-wasm/lua_check.cpp. Licence: LICENSE-lua.txt.",
    `Roblox API definitions: luau-lsp ${DEFS_COMMIT}, MIT (JohnnyMorganz).`,
    "Formatter: StyLua 2.6.0 (@johnnymorganz/stylua), MPL-2.0, unmodified: https://github.com/JohnnyMorganz/StyLua",
    "",
  ].join("\n"),
);
console.log(`luau tools in ${out}`);
