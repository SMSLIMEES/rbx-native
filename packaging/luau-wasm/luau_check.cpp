// Luau's own type checker (Analysis, from luau-lang/luau) for RobloxExplorer's
// script editor, as a WebAssembly module with a small C interface. The page
// runs it in a Web Worker (crates/rbx_explorer/web/luau.js); build.sh builds
// it with wasi-sdk.
//
// Strings cross the boundary as (pointer, length) in the module's memory:
// the caller allocates with `rbx_alloc` and frees with `rbx_free`; a call's
// result stays in a buffer of the module's until the next call
// (`rbx_out_ptr`, `rbx_out_len`).
//
// It is set up the way Luau's own `luau-analyze` is: every non-experimental
// `Luau*` flag on, lints on, nonstrict unless a script says otherwise. The
// caller picks the solver: the page uses the classic one, which in
// nonstrict scripts still reports what the new one only reports in strict
// ones (a misspelt member, a wrong argument), and is 2-4 times faster. Diagnostics come back as JSON in the editor's shape:
// `[{l, c, el, ec, s, k, code, m}]`, columns in UTF-16 units.

#include "Luau/BuiltinDefinitions.h"
#include "Luau/Common.h"
#include "Luau/Config.h"
#include "Luau/ConfigResolver.h"
#include "Luau/Error.h"
#include "Luau/ExperimentalFlags.h"
#include "Luau/FileResolver.h"
#include "Luau/Frontend.h"
#include "Luau/Linter.h"
#include "Luau/TypeInfer.h"

#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <memory>
#include <string>
#include <string_view>
#include <unordered_map>

#define EXPORT(name) extern "C" __attribute__((export_name(#name)))

namespace
{

struct Resolver : Luau::FileResolver
{
    std::unordered_map<std::string, Luau::SourceCode> modules;
    std::unordered_map<std::string, std::string> environments;

    std::optional<Luau::SourceCode> readSource(const Luau::ModuleName& name) override
    {
        auto it = modules.find(name);
        if (it == modules.end())
            return std::nullopt;
        return it->second;
    }

    // The editor rewrites `require(script.Parent.Module)` to
    // `require("m<id>")`: a module by its name, nothing else.
    std::optional<Luau::ModuleInfo> resolveModule(const Luau::ModuleInfo*, Luau::AstExpr* expr, const Luau::TypeCheckLimits&) override
    {
        while (auto group = expr->as<Luau::AstExprGroup>())
            expr = group->expr;
        auto text = expr->as<Luau::AstExprConstantString>();
        if (!text)
            return std::nullopt;
        std::string name(text->value.data, text->value.size);
        if (!modules.count(name))
            return std::nullopt;
        return Luau::ModuleInfo{name};
    }

    std::optional<std::string> getEnvironmentForModule(const Luau::ModuleName& name) const override
    {
        auto it = environments.find(name);
        if (it == environments.end())
            return std::nullopt;
        return it->second;
    }
};

struct Checker
{
    Resolver resolver;
    Luau::NullConfigResolver config;
    std::unique_ptr<Luau::Frontend> frontend;
};

Checker* checker = nullptr;
std::string out;

std::string_view view(const char* data, size_t size)
{
    return std::string_view(data ? data : "", data ? size : 0);
}

void jsonString(std::string& to, std::string_view text)
{
    to += '"';
    for (unsigned char c : text)
    {
        switch (c)
        {
        case '"':
            to += "\\\"";
            break;
        case '\\':
            to += "\\\\";
            break;
        case '\n':
            to += "\\n";
            break;
        case '\r':
            to += "\\r";
            break;
        case '\t':
            to += "\\t";
            break;
        default:
            if (c < 0x20)
            {
                char buffer[8];
                snprintf(buffer, sizeof(buffer), "\\u%04x", c);
                to += buffer;
            }
            else
                to += char(c);
        }
    }
    to += '"';
}

// Line starts of a source, to turn Luau's byte columns into UTF-16 ones.
struct Lines
{
    const std::string* text = nullptr;
    std::vector<size_t> starts;

    explicit Lines(const std::string* text)
        : text(text)
    {
        if (!text)
            return;
        starts.push_back(0);
        for (size_t i = 0; i < text->size(); ++i)
            if ((*text)[i] == '\n')
                starts.push_back(i + 1);
    }

    unsigned utf16(unsigned line, unsigned column) const
    {
        if (!text || line >= starts.size())
            return column;
        size_t from = starts[line];
        size_t end = line + 1 < starts.size() ? starts[line + 1] : text->size();
        size_t to = std::min(end, from + column);
        unsigned units = 0;
        for (size_t i = from; i < to;)
        {
            unsigned char c = (unsigned char)(*text)[i];
            size_t width = c < 0x80 ? 1 : c < 0xE0 ? 2 : c < 0xF0 ? 3 : 4;
            units += width == 4 ? 2 : 1;
            i += width;
        }
        return units;
    }
};

void diagnostic(
    std::string& to,
    const Lines& lines,
    const Luau::Location& location,
    const char* severity,
    const char* kind,
    const std::string& code,
    std::string_view message
)
{
    if (to.size() > 1)
        to += ',';
    to += "{\"l\":" + std::to_string(location.begin.line);
    to += ",\"c\":" + std::to_string(lines.utf16(location.begin.line, location.begin.column));
    to += ",\"el\":" + std::to_string(location.end.line);
    to += ",\"ec\":" + std::to_string(lines.utf16(location.end.line, location.end.column));
    to += ",\"s\":\"";
    to += severity;
    to += "\",\"k\":\"";
    to += kind;
    to += "\",\"code\":";
    to += code;
    to += ",\"m\":";
    jsonString(to, message);
    to += '}';
}

void setFlags()
{
    for (Luau::FValue<bool>* flag = Luau::FValue<bool>::list; flag; flag = flag->next)
        if (strncmp(flag->name, "Luau", 4) == 0 && !Luau::isAnalysisFlagExperimental(flag->name))
            flag->value = true;
    // luau-lsp raises this to load Roblox's definitions ("code is too
    // complex" otherwise).
    for (Luau::FValue<int>* flag = Luau::FValue<int>::list; flag; flag = flag->next)
        if (strcmp(flag->name, "LuauTarjanChildLimit") == 0 && flag->value < 15000)
            flag->value = 15000;
}

int fail(const char* what)
{
    out = what;
    return 0;
}

} // namespace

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

/// Starts the checker: `strict` makes scripts without a mode comment strict,
/// `oldSolver` uses the old type solver instead of the new one.
EXPORT(rbx_init) int rbxInit(int strict, int oldSolver)
{
    try
    {
        setFlags();
        delete checker;
        checker = new Checker();
        checker->config.defaultConfig.mode = strict ? Luau::Mode::Strict : Luau::Mode::Nonstrict;
        Luau::FrontendOptions options;
        options.runLintChecks = true;
        options.retainFullTypeGraphs = false;
        checker->frontend = std::make_unique<Luau::Frontend>(
            oldSolver ? Luau::SolverMode::Old : Luau::SolverMode::New, &checker->resolver, &checker->config, options
        );
        Luau::registerBuiltinGlobals(*checker->frontend, checker->frontend->globals);
        Luau::freeze(checker->frontend->globals.globalTypes);
        out = "0.746";
        return 1;
    }
    catch (const std::exception& error)
    {
        return fail(error.what());
    }
}

/// Loads a definitions file (`declare ...`) into the globals, or with an
/// environment name into that environment only. On failure `out` says why.
EXPORT(rbx_add_definition) int rbxAddDefinition(
    const char* name,
    size_t nameSize,
    const char* source,
    size_t sourceSize,
    const char* env,
    size_t envSize
)
{
    if (!checker)
        return fail("not started");
    try
    {
        Luau::Frontend& frontend = *checker->frontend;
        std::string package(view(name, nameSize));
        std::string environment(view(env, envSize));
        Luau::ScopePtr scope = environment.empty() ? frontend.globals.globalScope : frontend.getEnvironmentScope(environment);
        if (!scope)
            scope = frontend.addEnvironment(environment);
        Luau::unfreeze(frontend.globals.globalTypes);
        Luau::LoadDefinitionFileResult result =
            frontend.loadDefinitionFile(frontend.globals, scope, view(source, sourceSize), "@" + package, false, false);
        Luau::freeze(frontend.globals.globalTypes);
        frontend.clear();
        if (!result.success)
        {
            out.clear();
            for (const Luau::ParseError& error : result.parseResult.errors)
                out += package + ":" + std::to_string(error.getLocation().begin.line + 1) + ": " + error.getMessage() + "\n";
            if (result.module)
                for (const Luau::TypeError& error : result.module->errors)
                    out += package + ":" + std::to_string(error.location.begin.line + 1) + ": " +
                           Luau::toString(error, Luau::TypeErrorToStringOptions{&checker->resolver}) + "\n";
            if (out.empty())
                out = package + ": could not be loaded";
            return 0;
        }
        out.clear();
        return 1;
    }
    catch (const std::exception& error)
    {
        return fail(error.what());
    }
}

/// Sets a script's text (`module`: a ModuleScript) and the environment its
/// globals come from (empty: none).
EXPORT(rbx_set_module) int rbxSetModule(
    const char* name,
    size_t nameSize,
    const char* source,
    size_t sourceSize,
    int module,
    const char* env,
    size_t envSize
)
{
    if (!checker)
        return fail("not started");
    try
    {
        std::string key(view(name, nameSize));
        Luau::SourceCode code{std::string(view(source, sourceSize)), module ? Luau::SourceCode::Module : Luau::SourceCode::Script};
        std::string environment(view(env, envSize));
        Resolver& resolver = checker->resolver;
        auto it = resolver.modules.find(key);
        bool existed = it != resolver.modules.end();
        auto oldEnv = resolver.environments.find(key);
        bool sameEnv = environment.empty() ? oldEnv == resolver.environments.end()
                                           : oldEnv != resolver.environments.end() && oldEnv->second == environment;
        if (existed && it->second.source == code.source && it->second.type == code.type && sameEnv)
            return 1;
        resolver.modules[key] = std::move(code);
        if (environment.empty())
            resolver.environments.erase(key);
        else
            resolver.environments[key] = environment;
        // A new module may be what an earlier require couldn't find.
        if (existed)
            checker->frontend->markDirty(key);
        else
            checker->frontend->clear();
        return 1;
    }
    catch (const std::exception& error)
    {
        return fail(error.what());
    }
}

/// Forgets every script (not the definitions).
EXPORT(rbx_clear_modules) void rbxClearModules()
{
    if (!checker)
        return;
    checker->resolver.modules.clear();
    checker->resolver.environments.clear();
    checker->frontend->clear();
}

/// Checks a script; `out` is its diagnostics as JSON.
EXPORT(rbx_check) int rbxCheck(const char* name, size_t nameSize)
{
    if (!checker)
        return fail("not started");
    try
    {
        std::string key(view(name, nameSize));
        Luau::CheckResult result = checker->frontend->check(key);
        auto source = checker->resolver.modules.find(key);
        Lines lines(source == checker->resolver.modules.end() ? nullptr : &source->second.source);
        out = "[";
        Luau::TypeErrorToStringOptions options{&checker->resolver};
        bool parses = true;
        for (const Luau::TypeError& error : result.errors)
        {
            if (error.moduleName != key)
                continue;
            bool syntax = Luau::get<Luau::SyntaxError>(error) != nullptr;
            parses = parses && !syntax;
            diagnostic(
                out, lines, error.location, "error", "type", syntax ? std::string("\"syntax\"") : std::to_string(error.code()), Luau::toString(error, options)
            );
        }
        // Hints about a script that does not parse are about the parser's
        // guesses (a local named `%error-id%`): only its errors count.
        if (!parses)
        {
            out += "]";
            return 1;
        }
        for (const Luau::LintWarning& warning : result.lintResult.errors)
            diagnostic(
                out, lines, warning.location, "error", "lint", std::string("\"") + Luau::LintWarning::getName(warning.code) + "\"", warning.text
            );
        for (const Luau::LintWarning& warning : result.lintResult.warnings)
            diagnostic(
                out, lines, warning.location, "warning", "lint", std::string("\"") + Luau::LintWarning::getName(warning.code) + "\"", warning.text
            );
        out += "]";
        return 1;
    }
    catch (const std::exception& error)
    {
        return fail(error.what());
    }
}
