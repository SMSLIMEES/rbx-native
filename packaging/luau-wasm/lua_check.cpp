// Lua 5.5's own parser (lua.org's sources, unmodified) for RobloxExplorer's
// script editor: whether a .lua file compiles, and if not, where and why.
// Nothing is run: the chunk is only loaded (compiled), with no libraries.
//
// Built as C++ (Lua supports it), so Lua's errors unwind as C++ exceptions
// rather than through setjmp/longjmp, which WebAssembly has no plain form
// of. Same string convention as luau_check.cpp.

extern "C++" {
#include "lua.h"
#include "lauxlib.h"
}

#include <cstdlib>
#include <string>

#define EXPORT(name) extern "C" __attribute__((export_name(#name)))

namespace
{
std::string out;
}

EXPORT(rbx_alloc) void* rbxAlloc(size_t size)
{
    return malloc(size ? size : 1);
}

EXPORT(rbx_free) void rbxFree(void* pointer)
{
    free(pointer);
}

EXPORT(rbx_out_ptr) const char* rbxOutPtr()
{
    return out.data();
}

EXPORT(rbx_out_len) size_t rbxOutLen()
{
    return out.size();
}

/// Lua's version, e.g. "Lua 5.5.1".
EXPORT(rbx_version) int rbxVersion()
{
    out = LUA_RELEASE;
    return 1;
}

/// Compiles `source` as a chunk named `=chunk`: 1 if it compiles, else 0
/// with Lua's message in `out` ("chunk:12: unexpected symbol near 'x'").
EXPORT(rbx_syntax) int rbxSyntax(const char* source, size_t size)
{
    lua_State* L = luaL_newstate();
    if (!L)
    {
        out = "chunk: not enough memory";
        return 0;
    }
    int status = luaL_loadbufferx(L, source ? source : "", source ? size : 0, "=chunk", "t");
    if (status == LUA_OK)
        out.clear();
    else
    {
        size_t length = 0;
        const char* message = lua_tolstring(L, -1, &length);
        out.assign(message ? message : "chunk: error", message ? length : 11);
    }
    lua_close(L);
    return status == LUA_OK;
}
