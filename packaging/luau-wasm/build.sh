#!/usr/bin/env bash
# Builds the script editor's checkers as WebAssembly, from the official
# sources (pinned and hash-checked):
#
#   luau-check.wasm  Luau's type checker (luau-lang/luau, Analysis), see
#                    luau_check.cpp
#   lua-check.wasm   Lua's parser (lua.org, via github.com/lua/lua), see
#                    lua_check.cpp
#
# Needs wasi-sdk 33 or later (C++ exceptions, which Luau uses):
#   WASI_SDK_PATH=/opt/wasi-sdk packaging/luau-wasm/build.sh [out-dir]
# Any clang that targets wasm32-wasip1 with an exceptions-enabled sysroot
# works too: set CXX, and WASM_CFLAGS / WASM_LDFLAGS for its sysroot and
# unwinder (default: wasi-sdk's own, `-lunwind`).
#
# CI runs this in .github/workflows/luau-wasm.yml (cached by these files'
# hash) and hands the output to the Android and Windows builds;
# scripts/fetch-luau-tools.mjs copies it next to the page.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
out="$(mkdir -p "${1:-$root/target/luau-wasm/out}" && cd "${1:-$root/target/luau-wasm/out}" && pwd)"
work="${LUAU_WASM_WORK:-$root/target/luau-wasm}"
mkdir -p "$work"

LUAU_VERSION=0.746
LUAU_SHA256=5bdfb1fb6f5bbd0af7056ba07f4e91043dd5615a7a9a61ed1498f8f67b991ac1
LUA_VERSION=5.5.1
LUA_SHA256=ffed0b0e2987e66b0142491b26c63170ffd2d86e425ff3703799f4933fd91810

fetch() { # url sha256 file
  local file="$work/$3"
  if [ -f "$file" ] && echo "$2  $file" | sha256sum -c --status; then return; fi
  curl -fsSL --retry 3 -o "$file.part" "$1"
  echo "$2  $file.part" | sha256sum -c --status || { echo "$1: hash mismatch" >&2; exit 1; }
  mv "$file.part" "$file"
}
unpack() { # tarball dir
  if [ ! -d "$work/$2" ]; then
    mkdir -p "$work/$2.part"
    tar xzf "$work/$1" -C "$work/$2.part" --strip-components=1
    mv "$work/$2.part" "$work/$2"
  fi
}
fetch "https://codeload.github.com/luau-lang/luau/tar.gz/refs/tags/$LUAU_VERSION" "$LUAU_SHA256" "luau-$LUAU_VERSION.tar.gz"
fetch "https://codeload.github.com/lua/lua/tar.gz/refs/tags/v$LUA_VERSION" "$LUA_SHA256" "lua-$LUA_VERSION.tar.gz"
unpack "luau-$LUAU_VERSION.tar.gz" "luau-$LUAU_VERSION"
unpack "lua-$LUA_VERSION.tar.gz" "lua-$LUA_VERSION"
luau="$work/luau-$LUAU_VERSION"
lua="$work/lua-$LUA_VERSION"

if [ -z "${CXX:-}" ]; then
  : "${WASI_SDK_PATH:?set WASI_SDK_PATH to a wasi-sdk (33 or later), or CXX}"
  CXX="$WASI_SDK_PATH/bin/clang++"
  WASM_CFLAGS="${WASM_CFLAGS:---sysroot=$WASI_SDK_PATH/share/wasi-sysroot}"
  WASM_LDFLAGS="${WASM_LDFLAGS:--lunwind}"
fi
read -r -a extra_c <<<"${WASM_CFLAGS:-}"
read -r -a extra_ld <<<"${WASM_LDFLAGS:--lunwind}"
# Standard (not legacy) wasm exceptions: what wasi-sdk's libraries use.
eh=(-fwasm-exceptions -mllvm -wasm-use-legacy-eh=false)
cflags=(--target=wasm32-wasip1 "${extra_c[@]}" -O2 -DNDEBUG "${eh[@]}" -w)
ldflags=(--target=wasm32-wasip1 "${extra_c[@]}" "${eh[@]}" -mexec-model=reactor
  -Wl,-z,stack-size=8388608 -Wl,--strip-all "${extra_ld[@]}")

# Luau: what Analysis needs (Sources.cmake lists them by library).
sources() { # library
  awk -v lib="$1" '
    $0 ~ "^target_sources\\(" lib " PRIVATE" { on = 1; next }
    on && /\)/ { on = 0 }
    on && /\.cpp/ { gsub(/[ \t]/, ""); print }
  ' "$luau/Sources.cmake"
}
includes=()
for lib in Common Ast Config Analysis EqSat Compiler Bytecode VM; do
  [ -d "$luau/$lib/include" ] && includes+=(-I "$luau/$lib/include")
done
mkdir -p "$work/obj/luau" "$work/obj/lua"
list="$work/obj/luau.list"
: >"$list"
# (Analysis runs user-defined type functions in Luau's VM: hence Compiler,
# Bytecode and VM.)
for lib in Luau.Common Luau.Ast Luau.Config Luau.Analysis Luau.EqSat Luau.Compiler Luau.Bytecode Luau.VM; do
  sources "$lib" >>"$list"
done
echo "$here/luau_check.cpp" >>"$list"

compile() { # source object flags...
  local src="$1" obj="$2"
  shift 2
  if [ ! -f "$obj" ] || [ "$src" -nt "$obj" ]; then
    "$CXX" "$@" -c "$src" -o "$obj.part" && mv "$obj.part" "$obj"
  fi
}
# One object per call, the flags from LUAU_FLAGS (one per line).
compile_luau() {
  local flags
  mapfile -t flags <<<"$LUAU_FLAGS"
  compile "$1" "$2" "${flags[@]}"
}
export -f compile compile_luau
export CXX
# (TypedAllocator's mmap is for a debug flag that stays off: WASI's
# emulation is enough to compile it.)
LUAU_FLAGS="$(printf '%s\n' "${cflags[@]}" -std=c++17 -D_WASI_EMULATED_MMAN -D_WASI_EMULATED_PROCESS_CLOCKS "${includes[@]}")"
LUAU_FLAGS="${LUAU_FLAGS%$'\n'}"
export LUAU_FLAGS
jobs="${JOBS:-$(nproc 2>/dev/null || echo 2)}"
objects=()
while read -r rel; do
  case "$rel" in /*) src="$rel" ;; *) src="$luau/$rel" ;; esac
  [ -f "$src" ] || continue
  obj="$work/obj/luau/$(echo "$rel" | tr '/' '_' | sed 's/\.cpp$/.o/')"
  objects+=("$obj")
  printf '%s\0%s\0' "$src" "$obj"
done <"$list" >"$work/obj/luau.jobs"
echo "compiling ${#objects[@]} Luau sources ($jobs at a time)"
xargs -0 -n 2 -P "$jobs" bash -c 'compile_luau "$1" "$2"' _ <"$work/obj/luau.jobs"
"$CXX" "${ldflags[@]}" "${objects[@]}" -lwasi-emulated-mman -lwasi-emulated-process-clocks -o "$out/luau-check.wasm"

# Lua: the core and the auxiliary library, as C++ (`l_signalT`: Lua's only
# use of <signal.h>, which WASI lacks, is that type).
lua_objects=()
for name in lapi lcode lctype ldebug ldo ldump lfunc lgc llex lmem lobject lopcodes lparser \
  lstate lstring ltable ltm lundump lvm lzio lauxlib; do
  obj="$work/obj/lua/$name.o"
  compile "$lua/$name.c" "$obj" "${cflags[@]}" -x c++ -std=c++17 -Dl_signalT=int -I "$lua"
  lua_objects+=("$obj")
done
compile "$here/lua_check.cpp" "$work/obj/lua/lua_check.o" "${cflags[@]}" -std=c++17 -I "$lua"
"$CXX" "${ldflags[@]}" "${lua_objects[@]}" "$work/obj/lua/lua_check.o" -o "$out/lua-check.wasm"

cp "$luau/LICENSE.txt" "$out/LICENSE-luau.txt"
# Lua's licence is the notice at the end of lua.h.
sed -n '/^\* Copyright/,/^\* SOFTWARE OR/p' "$lua/lua.h" | sed 's/^\* \{0,1\}//' >"$out/LICENSE-lua.txt"
ls -l "$out"
