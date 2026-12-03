#!/usr/bin/env node
// Loads both checkers the way the page does (with `openChecker` from
// crates/rbx_explorer/web/luau.js) and checks that they answer:
//
//   node packaging/luau-wasm/smoke-test.mjs [dir-with-the-wasm-files]

import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const dir = resolve(process.argv[2] ?? join(root, "target/luau-wasm/out"));
const page = readFileSync(join(root, "crates/rbx_explorer/web/luau.js"), "utf8")
  .replace(/^export /gm, "")
  .replace("import.meta.url", JSON.stringify("file:///page/"));
const openChecker = new Function(`${page}\nreturn openChecker;`)();

let failed = 0;
function expect(what, ok, detail) {
  console.log(`${ok ? "ok  " : "FAIL"} ${what}${ok ? "" : `: ${detail}`}`);
  if (!ok) failed++;
}

const lua = await openChecker(readFileSync(join(dir, "lua-check.wasm")));
const [, version] = lua.call("rbx_version");
expect("Lua's version", version === "Lua 5.5.1", version);
expect("Lua 5.5 code compiles", lua.call("rbx_syntax", "global x\nlocal y <const> = 1 // 2 | 3\nx = y\n")[0], "");
const [ok, message] = lua.call("rbx_syntax", "local x <const> = 1\nx = 2\n");
expect("Lua finds an error", !ok && message.startsWith("chunk:2:"), message);

const luau = await openChecker(readFileSync(join(dir, "luau-check.wasm")));
const [started, luauVersion] = luau.call("rbx_init", 0, 1);
expect("Luau starts", started && luauVersion === "0.746", luauVersion);
const [defined, why] = luau.call("rbx_add_definition", "test", "declare function shout(text: string): string\n", "");
expect("Luau reads definitions", defined, why);
luau.call("rbx_set_module", "main", "local n: number = shout(1)\nlocal unused = 2\nlocal = \n", 0, "");
const [checked, json] = luau.call("rbx_check", "main");
const found = checked ? JSON.parse(json) : [];
expect("Luau reports a syntax error", found.some((d) => d.code === "syntax"), json);
luau.call("rbx_set_module", "main", "local n: number = shout(1)\nlocal unused = 2\n", 0, "");
const again = JSON.parse(luau.call("rbx_check", "main")[1]);
expect("Luau reports type errors", again.some((d) => d.k === "type" && d.l === 0), JSON.stringify(again));
expect("Luau reports lint warnings", again.some((d) => d.code === "LocalUnused"), JSON.stringify(again));
process.exit(failed ? 1 : 0);
