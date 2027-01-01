# Loi — Canonical Syntax (SINTAXE)

**This file is the canonical surface reference.** Every example, test, library,
website snippet and generated binding must use exactly these forms. When in
doubt, this file wins; if this file and the compiler disagree, fix one of them
in the same change.

Decisions and rationale live in [`development/DECISIONS.md`](development/DECISIONS.md)
and the project rules in [`AGENTS.md`](AGENTS.md). Building the compiler requires
Rust 1.88 or newer, as declared by `rust-version` in `Cargo.toml`.

**Rule of thumb:** *braces are scopes, brackets are data, arrows are movement.*

---

## 1. Lexical rules

- Source files end in `.loi`.
- Comments are `// ...` and run to the end of the line.
- Statements are separated by newlines. A `}` also ends the previous statement.
- Keywords (the complete set):

  ```text
  alloc  and  as  async  await  break  choice  clone  comptime  continue  else
  extern false  flow for    give   guard   if      import  in   is    mark
  mut    not    opaque open  or     protect quote   region sealed shape splice true
  unquote unsafe while with
  ```

- Direction glyphs: `<-` (read), `->` (write), `<->` (read/write), `=>` (result).
- Multi-character tokens use longest match first:

  ```text
  <->   <-   =>   ..   ->   <<=   >>=   <<   >>
  +=    -=   *=   /=   %=    &=    |=    ^=
  ==    !=   <=   >=   &     |     ^     ~
  ```

- Identifiers start with a letter or `_`. The single name `_` is a discard.
  A qualified name such as `math::sum` or `geo::Point` is one identifier token
  whose parts are separated by `::`; member access still uses `.`
  (`geo::Color.Red`).
- Integer literals: decimal, `0x` hexadecimal, `0b` binary, with `_` separators.
- Float literals: decimal point and/or exponent (`1.0`, `1e9`, `2.5e-3`).
- String literals use double quotes. Escapes: `\n`, `\t`, `\r`, `\0`, `\\`,
  `\"`, `\xNN` (ASCII `0x00`–`0x7f`).

---

## 2. Types

| Type | Meaning |
|---|---|
| `i8 i16 i32 i64` | signed integers |
| `u8 u16 u32 u64` | unsigned integers |
| `f32 f64` | floating point |
| `bool` | `true` / `false` |
| `[T]` | slice: pointer + length, bounds checked |
| `Name` | a declared `shape`, `mark` or `choice` |
| `Name<T, ...>` | an instantiation of a generic shape, `choice` or `flow` |
| `Name` | a declared `opaque` foreign handle |
| `cstr` | NUL-terminated C string handle (FFI only) |
| `callback` | C function pointer with fixed ABI (FFI only) |
| `callback(T, ...) => R` | C function pointer with an explicit signature (FFI only); `R` may be `void` |
| `ptr<T>` | raw nullable pointer (explicit, used with `extern flow` and inside `unsafe`/`protect`) |
| `Code` | comptime-only block of Loi statements produced by `quote` (§5.5a) |

There is no general `void`, no array type and no `nil`. Raw pointers are the
explicit type `ptr<T>`: nullable, written explicitly, used at `extern flow`
boundaries and in `unsafe`/`protect` blocks, with no runtime null, bounds or
lifetime checks. A function with no `=> T` returns nothing; `void` is written
only as a callback result.

- Slices are written **`[T]`**, never `[]T`.
- Generic instantiations are written **`Vec<T>`**. There is no type inference:
  every generic call, literal and choice variant spells its type arguments.
- Strings are `[u8]` at runtime. A string literal is a `[u8]` value.
- `cstr` values are constructed from string literals, returned by `extern flow`
  declarations, or produced by an explicit `as cstr` cast from `[u8]`. They can
  be passed back to C, compared with `==`/`!=` and ordering operators, and
  printed with `%s` or `{}`. They are not indexable or measurable directly;
  convert with `as [u8]` (see §6 casts).
- `callback` values are constructed only with `callback(flow)` (section 15.6).
  The signature is inferred from the target flow and must match the declared
  callback type at each use.   They are copyable and may be stored in locals, shapes and slices. A
  callback value can be called from Loi (`f(x)`, `h.op(x)`, `ops[i](x)`) with
  `<-` arguments that match its signature; it cannot be indexed or
  dereferenced as a pointer.

---

## 3. Declared data types

### 3.1 Shapes — product types

```loi
shape Vec2 { x: f64, y: f64 }

shape Particle {
    pos:   Vec2
    vel:   Vec2
    mass:  f64
    alive: bool = true
}
```

- `shape Name { ... }` declares a data-only type. No methods, no inheritance.
- Fields are `name: Type`, separated by commas or newlines; the trailing comma
  is optional.
- A field may have a default: `alive: bool = true`.
- Empty shape: `shape Empty {}`.
- Visibility: `open shape Name { ... }` exports the shape; the default is
  `sealed`. `sealed shape ...` is allowed for emphasis.
- A shape literal carries its type name and **braces**:

  ```loi
  origin <- Vec2 { x: 0, y: 0 }
  empty  <- Empty {}
  ```

- Complete initialization is the norm. Fields with defaults may be omitted; the
  default is applied. `-> shaped` out-parameters are initialized from their
  defaults by the backend before the body runs.

### 3.2 Marks — finite tag sets

```loi
mark Color { Red, Green, Blue }

open mark Flag {
    On
    Off
}

c <- Color.Green
if c != Color.Red { ... }
```

- `mark Name { ... }` declares a payload-free finite tag set. It is Loi's
  enum-like sum type; there is no C-style `enum` keyword.
- Variants are `Name.Variant` values, separated by commas or newlines; the
  trailing comma is optional. A bare variant name is not a value.
- Visibility follows the usual rule: `open mark ...` exports it, the default is
  `sealed`, and `sealed mark ...` is allowed for emphasis.
- Marks are scalar-like values. `==`, `!=` and the ordering operators are
  defined only between two values of the **same** mark; variants compare in
  declaration order. Arithmetic is not defined for marks.
- A mark may be stored in a flow parameter, a shape field or a `choice` payload.
  It copies like a scalar.

### 3.3 Choices — tagged payloads and generic choices

```loi
choice Result { Ok: i32, Err: i64 }
choice Option<T> { Some: T, None }

r <- Result.Ok(42)
if r is Result.Ok {
    print_int(r.Ok)
}
empty: Option<i32> <- Option<i32>.None
```

- `choice Name { Variant: Type, UnitVariant, ... }` declares a tagged union.
  It is Loi's union-like sum type; there is no C-style `union` keyword.
- Each variant declares one payload type (`Variant: Type`) or no payload
  (`Variant`). Variants are separated by commas or newlines; the trailing comma
  is optional. Visibility is `open` or `sealed` (the default).
- `Name.Variant(value)` constructs a payload variant with exactly one `<-`
  argument whose type matches the declared payload. A payload-free variant is
  a value written bare as `Name.Variant`; passing a value to it is an error.
- `choice Name<T, ...> { ... }` declares a generic choice. Every use supplies
  explicit type arguments (`Option<i32>.Some(1)`, `Option<i32>.None`,
  `is Option<i32>.Some`); instantiations are monomorphized before checking and
  code generation, like generic shapes.
- `value is Name.Variant` tests the active variant and produces `bool`. The
  right operand must be a variant of the same choice.
- `value.Variant` reads the payload. It is **checked at runtime** against the
  active tag; a wrong read aborts with
  `loi: choice 'Name' does not hold 'Variant' at <line>:<column>`. `is` does not
  statically narrow the type, so the same check applies even inside a matching
  branch. Payload reads are values; assigning to `value.Variant` is rejected.
  Reading a payload-free variant is an error.
- Payload types may be numeric scalars, `bool`, `mark`, `callback`, slices,
  fixed arrays and shapes of those (including shapes containing them). Nested
  choices, `cstr` and `opaque` handles are rejected. A callback payload stores
  the function pointer like a shape field; an array payload stores its elements
  by value:

```loi
choice Step {
    Stop
    Call: callback
    Bytes: [u8; 4]
}

s <- Step.Call(callback(handler))
b <- Step.Bytes([u8; 4: 1, 2, 3, 4])
```
- Choice names and mark names share the type namespace with shapes, opaque
  handles, flows and globals; duplicates are compile errors.

Generic choices declare type parameters after the name and accept variants
with and without payload:

```loi
choice Option<T> {
    Some: T
    Nil
}

flow show_optional
    <- v: Option<i32>
    => i32
{
    if v is Option<i32>.Some {
        => v.Some
    }
    => 0
}

flow get_or<T>
    <- value: Option<T>
    <- fallback: T
    => T
{
    if value is Option<T>.Some {
        => value.Some
    }
    => fallback
}

flow demo
    => i32
{
    v: Option<i32> <- Option<i32>.Some(5)
    w: Option<i32> <- Option<i32>.Nil
    if w is Option<i32>.Nil {
        => get_or<i32>(<- v, <- 1)
    }
    => 0
}
```

- Type parameters are declared as `choice Name<T, U> { ... }`. They may carry
  constraints like generic shapes (§5.4), for example `choice Box<T: Clone>`.
- Every instantiation supplies all type arguments explicitly; there is no
  inference. `Option` without `<...>` is an error. The type arguments appear
  in the type, the constructor and the `is` test (`Option<i32>.Some`,
  `Option<i32>.Nil`).
- Generic declarations are templates. The compiler monomorphizes each used
  instantiation before type checking and code generation, so `choice` payloads
  may use type parameters. The payload restrictions above apply to the
  concrete instantiation; for example, `Option<[u8]>` and `Option<[u8; 4]>` are
  accepted, while `Option<cstr>` is rejected.
- The C11 and LLVM backends support generic choices with and without payload.

### 3.4 Generic shapes

```loi
shape Vec<T> {
    data: [T]
    len:  u64
}

shape Pair<T, U> {
    first:  T
    second: U
}

numbers <- Vec<i32> { data: [i32: 1, 2, 3], len: 3 }
pair    <- Pair<i32, bool> { first: 1, second: true }
nested  <- Vec<Vec<i32>> { data: [Vec<i32>:], len: 0 }
```

- Type parameters are declared after the shape name: `shape Name<T, U> { ... }`.
  They may carry constraints (`shape Slot<T: Copy>`); see §5.4.
- Every instantiation supplies all type arguments explicitly; there is no
  inference. `Vec[...]` without `<...>` is an error.
- Generic declarations are templates. The compiler monomorphizes each used
  instantiation into a concrete shape before type checking and code generation.
- Type arguments may be primitives, shapes, slices, or other generic
  instantiations. The lexer's `>>` is split when closing nested arguments, and
  the split is undone when a speculative parse backtracks.
- A template that is never instantiated is still checked once, with `i32`
  substituted for every type parameter. This catches name, type and ownership
  errors in unused code. It is a smoke test, not a proof that the body is valid
  for every `T`; real uses are checked with their actual arguments.
- Instantiation is not allowed to recurse indefinitely. A template such as
  `f<T>` that instantiates `f<Vec<T>>` stops at a depth limit with a clear
  diagnostic instead of generating types forever.
- The generated C name for `Vec<i32>` is `Vec__i32`. If a user declaration
  already uses that name, or two instantiations mangle to the same identifier,
  the compiler reports the collision and suggests renaming the declaration or
  changing the type argument.

### 3.5 Layout attributes — `with`

A `with { ... }` block placed immediately before a declaration controls its
memory layout. It is not C or Rust attribute syntax: the keys are ordinary Loi
identifiers followed by `:`, so the block reads like a small configuration
record. Attributes are separated by commas or newlines.

```loi
with { packed: true }
shape Packet {
    tag:   u8
    value: u32
}

with { align: 16 }
shape CacheLine {
    id: u32
}

with { align: 32 }
COUNTER: i32 <- 7

with { inline: true }
flow checksum
    <- xs: [u8]
    => u32
{
    => 0
}
```

- `align: N` (shapes and globals) raises the minimum alignment to `N` bytes.
  `N` must be a positive power of two. On a shape, the type alignment and size
  are rounded up to `N`, exactly like C's `__attribute__((aligned(N)))`; a
  global is placed on an `N`-byte boundary.
- `packed: true` (shapes) removes padding between fields. `packed: false` is
  the default. Packing a shape also forces its own alignment to 1 unless
  `align` is also present.
- `inline: true` (flows) is a best-effort hint to inline the flow at call
  sites. It never changes the flow's ABI, effects or semantics; open flows keep
  external linkage. Sealed flows are already emitted as `static inline` in C,
  and LLVM records the hint as `inlinehint`. `inline: false` is the default.
- An attribute block belongs to exactly one declaration and may appear only
  before it; it is not a statement or an expression. When the declaration has
  visibility, write the block first: `with { ... } open shape Name { ... }`.
- Keys are validated per declaration kind and must not repeat. `align` on a
  `flow`, `packed` on a global, or an unknown key such as `endian` is a
  compile-time error with a suggestion listing the keys that are valid there.
- Attributes are metadata: they never change values, ownership or evaluation
  order. Code that does not need a specific layout can ignore the feature
  entirely.
- The C11 backend emits GNU `__attribute__((aligned(N)))` and
  `__attribute__((packed))`. The LLVM backend emits packed structs, explicit
  `align N` on globals and allocations, and zero-length aligned fields plus
  trailing padding to reproduce the C type layout.
- `align` and `packed` share one limitation in LLVM: a packed shape still has
  LLVM alignment 1 even when `align` is present, so embedding that combination
  as a field of another shape may not reproduce C's field offset. Prefer either
  `packed` or `align` when layout must match between backends exactly.

### 3.6 Declarative attributes — `@`

Declarative attributes are metadata that affect ABI, code generation,
conditional compilation and diagnostics. They are written **before** the
visibility and effect modifiers, one per line or stacked:

```loi
@inline
@cold
open flow checksum
    <- xs: [u8]
    => u32
{
    => 0
}

@deprecated("Use checksum_v2")
open flow checksum_v1 => u32 {
    => 0
}
```

Syntax: `@name`, or `@name(value, key = value, ...)`. Values are strings,
integers, booleans or identifiers. Attributes are prefix-only: a trailing form
such as `flow main => i32 @entry(console) { ... }` is rejected because an
identifier after the result type is ambiguous with the next declaration and
with Flow-Syntax clauses.

`with { ... }` (section 3.5) and `@attributes` are different tools:

- `with { ... }` holds **structural configuration** that already belongs to the
  Loi model: layout (`align`) and packing (`packed`).
- `@attributes` hold **semantic directives**: optimization hints, diagnostics,
  exported symbol names, calling conventions, entry kind and conditional
  compilation.

`@packed` is the one declarative alias for a `with` key; it exists because
packing changes ABI and may need to be conditional with `@cfg`.

| Attribute | Applies to | Arguments | Effect |
|---|---|---|---|
| `@inline` | flow | none | Inline hint (`always_inline` in C, `alwaysinline` in LLVM). |
| `@noinline` | flow | none | Prevent inlining (`noinline`). |
| `@cold` | flow | none | Mark a rarely executed path (`cold`). |
| `@deprecated("msg")` | any declaration | optional string | Warning at each call to the flow; the message is appended. |
| `@nodiscard` | flow | none | Warning when a call result is used as a bare statement. |
| `@export_name("sym")` | flow | one string, C identifier | Emit `sym` as the external symbol; the Loi name is unchanged. **Rejected on `main`** (entry point must remain `main`). |
| `@calling_convention("cc")` | flow, extern flow | one string | `"C"`, `"system"` or `"stdcall"`; mapped per backend. `"stdcall"` is rejected on unsupported targets (not 32-bit x86 Windows). |
| `@entry(console\|windows_gui)` | flow | one identifier | Declares the program entry kind. Only one per program. |
| `@cfg(key = "value", ...)` | any declaration, **import** | named string/identifier | Keep the declaration only when all conditions hold. |
| `@packed` | shape | none | Remove inter-field padding (same as `with { packed: true }`). |

Rules:

- Unknown attributes, duplicates, wrong declaration kinds, wrong argument
  counts and wrong argument types are compile errors. `@inline` with `@noinline`
  is an error. Only one `@entry` is allowed, and two `@export_name` values must
  differ.
- Warnings (`@deprecated`, `@nodiscard`) never become errors.
- `@export_name` changes only the emitted symbol. It is not a calling
  convention and does not change the Loi name, ownership or directions.
  **`@export_name` on `main` is rejected by the checker** (the program entry
  point must remain `main`; use a wrapper flow if a different symbol is needed).
- `@calling_convention("stdcall")` lowers to `__attribute__((stdcall))` in C and
  `x86_stdcallcc` in LLVM. `"C"` and `"system"` are the platform default.
  **`stdcall` is only valid on 32-bit x86 Windows**; on all currently supported
  targets (x86_64, aarch64, wasm32) the checker rejects it with a clear
  diagnostic. The backend never emits `x86_stdcallcc` on an incompatible target.
  If C and LLVM backends would differ, the checker emits an explicit diagnostic.
- `@entry(kind)` marks the program entry point and is only accepted on a flow
  named `main`. On any other flow the checker reports an error, so the
  attribute never sits on a declaration without effect.
- `@entry(console)` is the only implemented kind. `@entry(windows_gui)` is
  rejected with an error: the Windows subsystem flag and the `WinMain` startup
  wrapper are not emitted yet.

#### Conditional compilation with `@cfg`

```loi
@cfg(os = "windows")
open flow platform_init {
}

@cfg(os = "linux")
open flow platform_init {
}

@cfg(arch = "x86_64")
open flow fast_path {
}

@cfg(feature = "network")
open flow connect {
}

@cfg(os = "linux", arch = "x86-64", target_env = "gnu")
flow linux_x86_gnu_path {
}
```

- Keys: `os`, `arch`, `feature`, `target_env`. Several keys in one `@cfg` are
  combined with AND. Values may be a string or an identifier.
- Unknown keys are a compile-time error with a clear diagnostic
  (`unknown '@cfg' key '...'`; valid keys: `os`, `arch`, `feature`, `target_env`).
- Unknown values for `os`, `arch`, `target_env` do **not** error: the condition
  simply evaluates to false (the declaration becomes inactive). This allows
  forward compatibility with future targets.
- Architecture values are normalized: `x86-64`, `x86_64`, and `amd64` all mean
  the same architecture (`x86_64`); `aarch64` and `arm64` both mean `aarch64`;
  `wasm32`, `wasm32-wasi`, `wasm32-wasi-p1`, `wasm32-wasi-p2` all mean
  `wasm32`. The preferred spelling in source is `x86-64` and `aarch64`.
- OS values are normalized: `darwin` becomes `macos`.
- `target_env` is a free-form string (e.g., `gnu`, `msvc`, `musl`, `p1`); it is
  compared exactly (no normalization).
- `@cfg` is evaluated against the **resolved target** (from `--target` or the
  host) before name resolution and type checking. An inactive declaration is
  removed, so its body may refer to names that do not exist on the active target
  and its imports are not resolved/loaded. Inactive `@cfg` on an import means
  the import is skipped entirely (no file read, no missing-file error).
- Two mutually exclusive branches may declare the same name; only the active
  one survives.
- Two mutually exclusive `@cfg`-guarded imports may share the same alias.
  Two active imports with the same alias are still an error.
- `@cfg` is not a textual preprocessor. There is no `#define`, no token
  substitution and no textual `#if`. No `any(...)` or `not(...)` forms.
- `@cfg(feature = "...")` is true only when the build enables that feature.
  `loi build`, `loi check`, `loi gen`, `loi test` and `loi make` accept
  `--feature NAME` (repeatable) and `--no-default-features`:

  ```sh
  loi build main.loi --feature network
  loi make --feature network --no-default-features
  ```

- Default features come from the project manifest (`loi.zon` or `loi.toml` in
  the working directory): `features = ["network"]`. `--no-default-features`
  drops them. `loi make` passes the resolved set to the build script and its
  child builds through `LOI_FEATURES` and `LOI_NO_DEFAULT_FEATURES`.
- The build cache fingerprint includes the enabled feature set **and the target
  triple**, so switching targets or features rebuilds the affected objects
  instead of reusing stale ones. This covers the compiler build cache, the
  checker/monomorphizer stage cache and the `loi make` build-script cache.
- A `comptime if` expression that selects imports or declarations is not
  implemented. Use `@cfg` for target selection.

The `--target` flag accepts a full triple for cross-compilation without a
cross linker:

```sh
loi build main.loi --target x86_64-pc-windows-msvc
loi check main.loi --target aarch64-unknown-linux-gnu
loi gen main.loi --target wasm32-wasi
```

Supported triples: `wasm32-wasi` (also `wasm32`, `wasi`), `x86_64-pc-windows-msvc`
(also `x86_64-windows-msvc`), `x86_64-unknown-linux-gnu` (also `x86_64-linux-gnu`),
`aarch64-unknown-linux-gnu` (also `aarch64-linux-gnu`), `aarch64-apple-darwin`,
`x86_64-apple-darwin`. The C backend uses the same `--target` triple when
invoking clang; the LLVM backend targets the same triple. The cache key includes
the target so cross-target builds do not interfere.

The C backend `--target` behavior:
- For native targets, compiles with the host compiler normally.
- For cross targets, passes `--target=<triple>` to clang. This requires the
  target's libc headers to be available (e.g., via a sysroot or cross-compiler
  package). The C backend does **not** run a cross linker; it emits C source
  and relies on clang to produce the object file. The `loi check` path uses
  `@cfg` evaluation without any backend, so it works for any declared target
  without needing a cross toolchain.

The module-interface fingerprint (the build cache) includes the attributes on
every visible declaration, so changing `@export_name`, `@calling_convention`,
`@entry`, `@packed` or a codegen hint invalidates dependent modules. The enabled
feature set is also part of the build fingerprint.

The LSP suggests attribute names after `@` with a short description.

---

## 4. Bindings and mutability

```loi
answer <- 42                 // immutable
mut total: i64 <- 0          // mutable, explicit type
mut buffer: [u8]             // uninitialized; only valid as an `->` target
name: Vec2 <- Vec2 { x: 1, y: 2 }
```

- `name <- value` declares an immutable binding.
- `mut name <- value` declares a mutable binding.
- `name: Type` and `mut name: Type` declare without an initializer. An
  uninitialized binding can only be passed to an `->` parameter; reading it
  first is a compile error.
- Assignment requires `mut`: `total = 5`, `total += 1`, `-=`, `*=`, `/=`, `%=`,
  `&=`, `|=`, `^=`, `<<=`, `>>=`.
- Shadowing in the same scope is a duplicate-declaration error.
- Scalars copy implicitly. Composite values move by ownership.

Top-level bindings are globals:

```loi
GREETING: [u8] <- "hello\n"
open mut LIMIT: i32 <- 3
```

Global initializers must be compile-time constants: literals, constant
expressions, constant globals, shape/slice literals, mark variants, choice
constructors and `comptime` calls. The C backend emits them as static
initializers, including nested shapes, slices, strings, marks and choices.
These initializers are strict C11: shapes use brace/designated initializers (no
compound literals), choices use brace initializers with a tag and payload, and
slice constants are backed by named `static` arrays emitted before the globals.
Globals can be read or cloned, but `give` cannot transfer ownership out of a
global or out of a field/element of one; use `clone(...)` instead.

---

## 5. Flows — functions

A flow declares, in its signature, every direction data moves.

### 5.1 Inline form

```loi
flow add(<- a: i32, <- b: i32) => i32 {
    => a + b
}

flow no_args_no_result {
}
```

### 5.2 Vertical form (canonical for real code)

```loi
open flow world_new
    <- count: u32
    <- size: Vec2
    -> w: World
{
    ...
}

sealed flow clamp
    <- v: f64
    <- lo: f64
    <- hi: f64
    => f64
{
    if v < lo { => lo }
    if v > hi { => hi }
    => v
}
```

- Visibility comes **before** `flow`: `open flow`, `sealed flow`. Default is
  `sealed`.
- Parameter direction is mandatory.
- The result clause is `=> T`. Omit it for no result.
- The body is always a `{ ... }` block.
- `main` is the entry point and returns `i32` by convention:

  ```loi
  open flow main
      => i32
  {
      => 0
  }
  ```

### 5.3 Generic flows

```loi
flow sum<T>
    <- xs: Vec<T>
    => i32
{
    mut total: i32 <- 0
    for i in 0..xs.len {
        total += xs.data[i] as i32
    }
    => total
}

flow main
    => i32
{
    xs <- Vec<i32> { data: [i32: 1, 2, 3], len: 3 }
    => sum<i32>(xs)
}
```

- Declare type parameters after the flow name: `flow name<T, U>`. They may
  carry bounds; see §5.4.
- Calls spell their type arguments: `sum<i32>(xs)`. There is no inference, and
  a generic flow without type arguments is an error.
- Passing a type argument to a non-generic flow is an error, as is the wrong
  number of arguments.
- Generic flows are monomorphized per instantiation, so each concrete type
  argument produces a separate compiled function. Unused generic flows are
  checked with `i32` placeholders, and recursive instantiations hit the same
  depth limit as generic shapes.

### 5.4 Generic constraints

```loi
flow copy_row<T: Clone>
    <- row: T
    => T
{
    => clone(row)
}

flow find<T: Clone + Eq>
    <- xs: [T]
    <- needle: T
    => i64
{
    for i in 0..xs.len {
        if xs[i] == needle {
            => i as i64
        }
    }
    => -1
}

shape Slot<T: Copy> {
    value: T
}

slot <- Slot<i32> { value: 7 }
index <- find<i32>([i32: 1, 2], 2)
```

- A type parameter may list constraints after a colon: `T: Clone`,
  `T: Clone + Eq`, `T: Clone + Copy + Ord`. Separate several parameters with
  commas: `find<T: Eq, U>`. Bounds apply to shapes and flows alike.
- `Clone`, `Copy`, `Eq` and `Ord` are the only accepted constraint names in this
  version. They are ordinary identifiers recognized only in bound position,
  not new keywords; any other name is a parse error naming the unknown
  constraint.
- A bound is checked when the template is instantiated with concrete type
  arguments, and the diagnostic points at the call or type use that triggered
  it, using source spelling (`Vec<i32>`, not the mangled `Vec__i32`). The
  exact set of types satisfying each bound is a language rule recorded in this
  reference.
- Bounds are documentation and validation only: they do not change mangled
  names, generated C or the ABI. `Clone` is satisfied by every Loi type,
  but cloning a value with slices still allocates and needs `protect`.
- `Ord` guarantees `<`, `<=`, `>` and `>=` for the instantiated type;
  `sort<T>` and `binary_search<T>` declare it. Opaque handles and
  callbacks have no order.

### 5.5 `comptime`

```loi
comptime flow double
    <- x: i32
    => i32
{
    => x * 2
}

LIMIT: i32 <- comptime double(21)   // 42, computed at compile time

flow next
    => i32
{
    => comptime double(4)           // 8, emitted as a literal
}
```

- `comptime flow` declares a pure flow that the compiler can evaluate. Its
  parameters must be `<-`; it may not use `alloc`, `protect`, I/O, `give`,
  `clone`, or mutate globals. Calls may only target other `comptime` flows and
  the pure math intrinsics (`sqrt`, `floor`, `ceil`, `fabs`, `pow`, `fmod`,
  `len`).
- `comptime expr` forces compile-time evaluation. It is valid only when the
  expression is constant: literals, constant globals, mark variants, choice
  constructors, pure operators/casts (including `is` and equality) and
  `comptime` calls.
- Global initializers, shape defaults and slice elements are constant contexts.
  A call to a non-`comptime` flow there is an error; the diagnostic underlines
  the offending call rather than the whole initializer.
- Evaluation is step-limited and call-depth-limited, so a recursive
  `comptime` flow produces a diagnostic instead of hanging the compiler.
- `comptime` arithmetic has the same semantics as runtime arithmetic for the
  result type: signed integer overflow is a compile error, unsigned arithmetic
  wraps at its declared width, and shifts are checked at that width. `as` is
  still an explicit truncating cast, so `300 as i8` is `44`. `f32` results are
  rounded to `f32` precision, so `comptime 1.0 / 3.0` used as `f32` matches the
  value the C backend computes at runtime.
- `==` and `!=` compare scalars, strings/`cstr` and composites structurally at
  compile time. Slices compare element by element, shapes compare field by
  field, and marks/choices compare tag and payload. Ordering (`<`, `<=`, `>`,
  `>=`) remains numeric-only and reports `comparison requires numeric
  compile-time values` for other composites.

### 5.5b Effect modifiers on flows

A flow declaration may carry effect modifiers before `flow`:

```loi
protect flow allocate {}
unsafe flow raw_operation {}
pure flow calculate {}
io flow read_data {}
alloc flow make_buffer {}
protect unsafe flow both {}
unsafe protect flow both_again {}
comptime protect flow generate {}
comptime protect unsafe flow generate_with_unsafe {}
```

- Modifiers may be written in any order. `comptime protect` is a two-word
  modifier; the parser also accepts `protect unsafe` and `unsafe protect`.
- A modifier may appear at most once. `protect protect flow f {}`,
  `unsafe unsafe flow f {}` and `comptime comptime flow f {}` are parse
  errors with the position of the repeated modifier.
- `pure` is incompatible with `io`, `alloc`, `protect` and `unsafe` on the
  same declaration; the parser reports the conflict.
- The checker enforces the declared contracts at the call site:

| Declaration | Caller requirement |
| --- | --- |
| `flow` | none |
| `protect flow` | an enclosing `protect { }` (or a `protect flow` body) |
| `unsafe flow` | an explicit `unsafe { }` block (or an `unsafe flow` body) |
| `protect unsafe flow` | both, independently |
| `comptime protect flow` | a `protect` context with the comptime temporary arena |

  `protect` does **not** grant `unsafe`: a `protect { raw_operation() }` where
  `raw_operation` is `unsafe flow` is rejected, and `unsafe { }` alone does not
  provide a protected region.
- `comptime protect flow` is accepted by the parser and the contract checker, and
  compile-time evaluation now runs with a tracked temporary arena: `alloc`,
  `protect` and `unsafe` are allowed in its body. Regular `comptime flow`
  bodies remain pure and still reject them. See `AUDIT.md` (BUG-004 fixed).

### 5.5d Async flows

```loi
async flow compute
    <- a: i32
    <- b: i32
    => i32
{
    => a * b + 1
}

flow main
    => i32
{
    task <- compute(6, 7)   // Task<i32>
    value <- await task     // i32
    => value
}
```

- `async` is an effect modifier and may be written in any order with the other
  flow modifiers (`async io flow`, `io async flow`).
- Calling an `async flow` starts one thread and returns `Task<T>`, where `T` is
  the declared result type. `await expr` consumes the task, joins the thread
  and produces `T`. The operand must have type `Task<T>`.
- `Task<T>` is not nameable in source and is not implicitly copyable. Awaiting
  a task moves it; a second `await` of the same binding is a use-after-move
  error. Use `give(task)` to transfer ownership without awaiting.
- First-phase restrictions, checked per concrete declaration (including
  generic instantiations): parameters must use `<-` and cannot be variadic;
  parameter and return types must be copyable handles or scalars (`i8`–`u64`,
  `f32`, `f64`, `bool`, `mark`, `callback`, `cstr`, `opaque`, `ptr<T>`).
  Async flows cannot be `extern` or `comptime`, cannot be `main`, cannot use
  `protect`/`alloc`, and cannot allocate in the caller arena. They cannot
  return `void` or a composite/slice/array/choice value.
- `await` is not allowed in a `comptime` expression.
- The C11 backend emits a `pthread_create` spawn helper for each async flow and
  a `pthread_join` await helper for each result type, and includes
  `<pthread.h>` only when the program declares an async flow. Awaiting frees
  the result buffer and the task/argument block.
- The LLVM backend emits pthread spawn/join support for async flows and
  `await`; it uses the same restrictions as C11 and is not available on Windows
  or wasm32 targets yet.

### 5.5c Fixed-size arrays

```loi
counts: [u8; 10] <- [0; 10]
values: [u8; 5] <- [u8; 5: 1, 2, 3, 4, 5]
```

- `[T; N]` is a type whose length is a positive compile-time integer.
  `[u8; 4]` and `[u8; 8]` are different types.
- `[value; N]` is the repeated initializer; the value is evaluated once and
  copied to each element.
- `[T; N: a, b, c]` is the explicit initializer. The element count must equal
  `N`; a negative or non-constant length is a checker error.
- The C11 and LLVM backends implement fixed arrays as first-class values:
  assignment, parameters, returns, indexing with bounds checks, equality,
  `clone`, globals, choice payloads and shape fields, including shapes stored
  in slices.

### 5.5a Code as a value: `quote`, `unquote` and `splice`

```loi
comptime flow require_range
    <- min: i32
    <- max: i32
    => Code
{
    => quote {
        if value < unquote(min) or value > unquote(max) {
            print_int(1)
        }
    }
}

flow validate_pressure
    <- value: i32
{
    splice require_range(0, 1000)
}
```

- `Code` is a comptime-only type. It is the value of a `quote { ... }` block: a
  piece of Loi syntax, not a string and not a runtime value. A `Code` value has
  no C representation and cannot be stored, returned by an ordinary flow or
  used as an expression.
- `quote { ... }` is allowed only inside a `comptime flow`. The compiler reports
  `'quote' is only allowed in a comptime flow` elsewhere, with a help line that
  points at `comptime flow`.
- `unquote(expr)` is allowed only inside a `quote`. The inner expression is
  evaluated at compile time and must produce a constant; the constant is
  reconstructed as an expression in the quoted block. Scalars become literals,
  slices and shapes become the corresponding literal expressions, and marks
  and choices are rebuilt as `Mark.Variant` / `Choice.Variant(payload)`.
  Nested `Code` values are rejected with
  `a 'Code' value cannot be unquoted as an expression; use 'splice'`.
- `splice expr` evaluates `expr` at compile time; it must produce `Code`. The
  statements of that value are inserted at the splice site before type checking
  and before either backend. A non-`Code` or non-constant expression reports
  `'splice' expects a comptime expression of type 'Code'`.
- Expansion happens before monomorphization and checking. The expanded program
  is what the ownership checker, warnings, C backend and LLVM backend see;
  comptime flows that produce `Code` are not emitted as runtime functions.
- See `examples/code_as_value.loi` for a realistic template used by two flows.

---

## 6. Directions

| Direction | At the declaration | At the call site | Semantics |
|---|---|---|---|
| `<-` | `<- x: T` | `f(x)` — no marker | read-only use of the caller value |
| `->` | `-> x: T` | `f(-> x)` | callee initializes the caller variable |
| `<->` | `<-> x: T` | `f(<-> x)` | callee reads and writes the caller variable |
| `=>` | `=> T` | result | the value flows out of the flow |
| `...` | `... xs: T` | `f(a, b)` — no marker | final input parameter collecting the trailing arguments as `[]T` |

Rules:

- A `<-` parameter may be read but never stored. Its whole value cannot be
  returned; use `clone(x)` for an owned copy. A slice-typed view of its storage
  may be returned — see §6 "Borrowed slice views".
- The C backend passes `<-` composites by value; slice headers inside them
  still refer to the caller's storage. The checker's borrow rules keep the
  parameter observationally read-only.
- An `->` parameter does not need an initial value at the call site.
- `<->` and `->` are exclusive: the same value cannot be passed twice, nor be
  used by another argument in the same call while a write direction is active.
- Passing the same value twice as `<-` is allowed.
- A call may declare any number of `->` parameters plus one `=> T`.
- `... xs: T` is a provisional final input parameter. The
  body sees `xs` as `[]T`, so `len(xs)` is the number of trailing arguments;
  `f()` gives an empty slice.
  There may be only one variadic parameter and it must come last. Its element
  type is restricted to numeric scalars, `bool`, `cstr` and opaque handles;
  composites, nested slices and callbacks are rejected. `extern flow` and
  callbacks cannot be variadic. Both backends pack the trailing values into a
  `LoiSlice`; no C varargs ABI is involved.
- `=>` is sugar for a hidden out-parameter; the surface meaning is "result".

---

## 7. Calling flows

```loi
sum <- add(2, 3)
world_new(256, Vec2 { x: 800, y: 600 }, -> w)   // `-> w` is required
step(<-> w, 1.0 / 60)                           // `<-> w` is required
bounce(<-> p, 0)
```

- Mark `->` and `<->` at every call site. Do not mark `<-`.
- All arguments are positional; there are no named arguments.
- A `flow` may be called before its declaration; declarations are collected
  first.

---

## 8. Results

```loi
=> value        // return a value
=>              // return from a flow with no result
```

- `return` is **not** Loi syntax.
- Every path of a non-void flow must produce a result.
- Returning data that points into a `<-` parameter is an error; return
  `clone(...)` or allocate owned data instead.

---

## 9. Control flow

```loi
if condition {
    ...
} else if other {
    ...
} else {
    ...
}

while condition {
    ...
}

for i in 0..n {
    ...
}

for <- item in items {
    ...
}

for <-> item in items {
    ...
}

for i, <- item in items {
    ...
}

for i, <-> item in items {
    ...
}

continue
break
```

- Ranges are half-open: `0..n` visits `0, 1, ..., n - 1`.
- `for <- x in xs` reads each element.
- `for <-> x in xs` mutably aliases each element in turn.
- `for i, <- x in xs` and `for i, <-> x in xs` also bind the zero-based
  element index. The index has type `u64` and is immutable. `_` may be used
  for either binding when it is not needed.
- Conditions are `bool`; there is no truthiness.
- `and`, `or`, `not` are the logical operators. `&&`, `||`, `!` are invalid.
- Equality `==` / `!=` is structural: numbers, `bool`, values of the same
  `mark`, `cstr`, opaque handles, shapes, choices and slices whose elements
  support equality. Shapes compare fields in declaration order, choices
  compare the active variant before its payload, and slices compare length and
  then elements. Operands must have the same type, except that numeric
  operands of different widths coerce to their common type.
- Ordering `<`, `<=`, `>` and `>=` follows the same lexicographic rule for
  numbers, `bool`, marks, `cstr`, shapes, choices and slices. Opaque handles
  and callbacks are not orderable; callbacks cannot be compared at all.

---

## 10. Expressions and operators

```loi
a + b   a - b   a * b   a / b   a % b
-a      not flag
a < b   a <= b   a > b   a >= b   a == b   a != b
value is Name.Variant
a and b   a or b
a & b   a | b   a ^ b   ~a
a << n  a >> n
value as i64
xs[i]          // bounds checked
shape.field
xs.len         // u64
await task     // Task<T> -> T (moves the task)
```

- Integer arithmetic is checked and platform-independent:
  - signed `+`, `-`, `*` and unary `-` **trap** on overflow;
  - unsigned `+`, `-`, `*` wrap modulo their declared width;
  - `/` and `%` trap on a zero divisor;
  - `MIN / -1` traps, while `MIN % -1` is `0`;
  - `/` truncates toward zero and `%` takes the sign of the dividend.
- `&`, `|`, `^` and `~` require integer operands and produce the checked
  common integer type. `~` is bitwise complement.
- `<<` and `>>` require integer operands. The shift count must be in
  `[0, width)`; an out-of-range count traps with `shift count out of range`.
  `<<` wraps at the declared width, `>>` is logical for unsigned operands and
  arithmetic for signed ones.
- A trap prints `loi: <message> at <line>:<column>` and exits with status 1.
  Literal-only expressions that overflow, divide by a constant zero or shift by
  an out-of-range constant are rejected at compile time instead.
- Compound assignments follow the binary rules, including `%=`, `&=`, `|=`,
  `^=`, `<<=` and `>>=`; `as` remains an unchecked truncating cast and is the
  explicit way to wrap a value.
- `value is Name.Variant` tests a `choice` tag and yields `bool`. Its right
  operand is variant syntax, not a general expression.
- `==`, `!=`, `<`, `<=`, `>` and `>=` compare structurally; the full rule is
  in §9.
- `as` is the only cast form. No `(T)x`.
- Precedence, from lowest to highest:
  `or` → `and` → comparisons (including `is`) → `|` → `^` → `&` → shifts → `+` `-` →
  `*` `/` `%` → `as` → unary `-` `~` `not`. When in doubt, use parentheses;
  the formatter preserves them. Bitwise and shift operators do not accept
  `bool`; use an integer type.
- Slice indexing is bounds checked at runtime and panics on failure.

### Evaluation order

- Operands are evaluated left to right. This covers binary operators, call and
  intrinsic arguments, slice and shape literal elements, an assignment target
  before its value, an index base before its index, and a range start before its
  end.
- Each operand's value is captured before a later operand runs. A program whose
  result would depend on C's unspecified operand or argument order is therefore
  well defined, not rejected.
- `and` and `or` still short-circuit: the right operand runs only when the left
  one does not decide the result.
- A compound assignment evaluates its target place first; when the right operand
  has effects, the target's old value is captured before that operand runs.
- The C backend uses generated temporaries for this order. No source syntax
  changes: `xs[first()] = second()` always calls `first()` before `second()`.

---

## 11. Ownership

- Every value has exactly one owner and one live name.
- `give(x)` transfers ownership; `x` is dead afterwards. A global, or a
  field/element of a global, cannot be given because there is no enclosing
  function that owns it; use `clone(...)` instead.

  ```loi
  a <- Vec2 { x: 1, y: 2 }
  b <- give(a)
  // a is dead here
  ```

- `clone(x)` makes an explicit duplicate. It is required for composite values.
  The source is only read, so it stays live after the clone.
- `clone` is a **deep copy**: when the value contains slices, every slice gets
  fresh arena storage, so mutating the clone never changes the source (and vice
  versa). Shapes and nested shapes are cloned recursively. Types without slices
  are still copied bit-wise.
- A deep clone allocates, so it is only legal inside a `protect` region (directly
  or through a flow whose caller provides one). Its result may not escape that
  region.
- Scalars copy implicitly; `clone` is never needed for them.
- `give(x.field)` and `give(x[i])` consume only that place when it holds a
  composite value. Siblings stay live, and a later write to the consumed place
  reinitializes it. Scalar fields and elements are copied without killing the
  owner; `give(x)` of the whole variable still kills `x`.

  ```loi
  tmp: u64 <- give(xs[i])
  xs[i] = give(xs[j])
  xs[j] = tmp
  ```

- A runtime index in a consumed path is a wildcard: after `give(xs[i])` of a
  composite element, every element of `xs` is considered moved until the whole
  slice is reinitialized.
- `give` and `clone` are compiler intrinsics, not ordinary flows.
- Two names for the same address (double reference) is a compile error.
- Slices and slice-containing composites move with ownership; there is no
  implicit deep copy.

### Lexical read views

A `<-` parameter is a read-only view of the caller's value that lives for the
call. The checker summarizes which paths each flow reads and forwards that
summary through flows that pass a `<-` parameter on to another flow. A
partially consumed composite may be passed as a read-only view when those reads
avoid every consumed path; a flow that reads a moved path is still rejected.

```loi
shape Pair {
    left: [u8]
    right: u64
}

flow right_only
    <- p: Pair
    => u64
{
    => p.right         // reads only p.right
}

flow main
    => i32
{
    protect {
        mut p: Pair
        alloc(-> p.left, u8, 1)
        p.right = 7
        taken <- give(p.left)       // p.left is consumed; p.right stays live
        print_int(right_only(p))    // ok: the view touches only p.right
        print_int(taken[0])
    }
    => 0
}
```

The view is lexical: it lasts for the call. A flow may not store the `<-`
parameter or return a non-slice part of it; `clone(...)` makes an owned copy.

### Borrowed slice views

`view(xs, start, end)` is a compiler intrinsic that returns a zero-copy
subslice of `xs`. It requires `start <= end <= xs.len` (checked at runtime) and
accepts only `<-` arguments. The result aliases the caller's storage: no
element is copied and no arena allocation happens. Because a slice is itself a
view over storage, a flow may return one borrowed from a `<-` parameter:

```loi
open flow window
    <- data: [u8]
    <- from: u64
    <- to: u64
    => [u8]
{
    => view(data, from, to)
}

flow main
    => i32
{
    protect {
        frame: [u8] <- [u8: 1, 2, 3, 4]
        head <- window(frame, 0, 2)
        tail <- view(head, 1, 2)     // a view of a view stays borrowed
        print_int(head[0] + tail[0]) // 1 + 2
    }
    => 0
}
```

Loans follow the value, not the flow boundary:

- A view keeps its source borrowed while the variable holding the view is in
  scope. Writing to, moving from, or passing as `<->` any overlapping path of
  the source is a compile error. The diagnostic points at the view creation.
- The loan ends when the view's scope ends. A source may be written again
  after that brace, provided the view did not escape it.
- Views may be returned from flows and forwarded through any number of flows.
  A view can reach a caller inside a returned composite or through a `->`
  parameter whose type contains a slice; in each case the caller's argument
  becomes the borrowed source at the call site.
- A loan tracks both its source and the slot of the holder that stores the
  view. Overwriting that slot releases the loan; writing a sibling field does
  not, and selecting a sub-place of a view keeps the loan with the selected
  value.
- `clone(x)` does not borrow: its result owns fresh storage.
- The source's storage region still applies. A view of a block-local slice
  literal cannot be stored in a variable that outlives that block.
- `stdlib/slice.loi` exposes `slice_view<T>` and `stdlib/vec.loi` exposes
  `vec_view<T>` for the same zero-copy operation. `as_slice<T>` remains the
  detached, allocating copy.

### Linear resources and `guard`

`guard` binds a non-memory resource and releases it once on every exit path.
The release flow is found by convention from the shape name: `Connection` uses
`connection_release`, `HttpClient` uses `http_client_release`. Its signature
must be exactly `flow <name>_release(<-> value: Shape)` with no result.

```loi
sealed flow connection_release
    <-> conn: Connection
{
    conn.alive = false
}

flow exchange
    <- id: u64
    => u64
{
    guard conn: Connection <- connect(id) {
        if conn.id == 0 { => 0 }    // connection_release runs first
        print_int(conn.id)
    }
    => 0
}
```

- The type annotation is optional; `guard conn <- connect(id)` infers it from
  the initializer.
- The release is inserted on normal completion, `=>`, `break` and `continue`.
  Nested guards unwind in LIFO order, and `break`/`continue` release only the
  guards entered inside the loop being left.
- The binding is immutable. Explicitly calling the release flow on it, moving
  it out with `give` or `<->`, or returning it is a compile error. Returning a
  scalar field is fine.
- `guard` requires a `shape`. `protect` is separate and still memory-only;
  release runs before any enclosing `protect` arena is restored. `guard` is
  not allowed in `comptime` flows.

---

## 12. Slices, allocation and `protect`

```loi
protect {
    mut items: [Item]
    alloc(-> items, Item, 4)
    items[0] = Item { value: 1 }

    for i in 0..items.len {
        items[i].value *= 2
    }
}
```

- `alloc(-> xs, T, n)` allocates `n` elements of `T` and writes the slice into
  `xs`. `alloc` is only legal inside a `protect` region (directly or through a
  call whose caller provides one).
- Everything allocated inside `protect { ... }` dies at the closing brace.
- Nothing allocated inside may escape the block. Writing scalar results into
  variables declared **before** the block is how data gets out.
- The arena grows in chunks instead of hitting a fixed 64 MiB limit.
  `--arena-size BYTES` sets the size of the first chunk (default 64 MiB);
  later chunks grow geometrically, and a single allocation larger than the
  current chunk gets its own chunk. Chunks are never moved, so existing slices
  stay valid. Leaving the block restores the arena offset.
- `protect` is memory-only. There is no `defer`, no `free`, no destructor;
  non-memory resources use `guard` (§11).
- `unsafe { ... }` opens an explicit unsafe context. Memory-affecting operations
  require `unsafe` or `protect`; an `unsafe` block containing memory operations
  must itself be inside `protect`.
- `len(xs)` and `xs.len` both return `u64`. `xs.len` is also writable through a
  mutable place (including a `->` or `<->` parameter), so a caller-owned buffer
  can be resized by a callee. The new length is used by runtime bounds checks,
  and a write beyond the slice's recorded capacity traps at runtime with
  `loi: slice length exceeds capacity at <line>:<column>`. `alloc` records that
  capacity; literals, `view`, I/O results, `clone` and shim-owned slices have
  capacity equal to their current length. `.cap` is not a member. A `<-`
  parameter stays read-only.

Slice literals:

```loi
inferred <- [1, 2, 3]                 // [i32]
explicit: [i32] <- [i32: 1, 2, 3]
empty: [i32] <- [i32:]
```

A **non-empty** slice literal has automatic storage in the enclosing lexical
block; it must not escape that block. The checker rejects returning it,
assigning it to a variable declared outside the block, or embedding it in a
shape that then escapes. Bind it to a local in the same block, or use `alloc`
for longer-lived data.

An **empty** slice literal (`[T:]`) needs no storage: it is the null slice
`{ data: NULL, len: 0 }`. It may escape freely — be returned, assigned into an
out-parameter, or stored in a shape declared outside a `protect` block. This is
how an empty collection can be constructed without allocating; the first
growth then uses `alloc` inside `protect`. Indexing an empty slice is still
bounds-checked at runtime, so it aborts rather than dereferencing null.

---

## 13. Imports and modules

```loi
import "stdlib/std.loi"              // binds module `std`
import "stdlib/math.loi" as m        // binds module `m`

sum <- m::sum<u8>([u8: 1, 2, 3])
p   <- m::Point { x: 1, y: 2 }
```

- Each source file is a **module**. Its default name is the file stem
  (`math.loi` → `math`); `as name` overrides that name for one import.
- An import brings the imported module's items into the program and binds its
  name in the importing file. Relative paths resolve from the importing file's
  directory; absolute paths are accepted. Each canonical file is loaded once
  per compilation unit; a diamond import does not duplicate declarations.
- A module's items may be named **unqualified**, exactly as before, or
  **qualified** as `module::item` in value, type and constructor positions
  (`m::flow`, `m::Shape`, `m::MARK.Variant`, `m::gen<i32>(x)`).
- `open` items are usable from other modules. `sealed` items (the default) are
  private: referring to one from another module is an error, qualified or not.
  A module may always use its own sealed items unqualified.
- Import cycles are errors. A file that appears twice under different aliases
  is one module with two names.
- Two modules may declare the same item name. An unqualified name binds to the
  current module when it declares that name, and to the only other declaration
  when the name is unique elsewhere. If several modules declare it and the
  current module does not, the name is ambiguous and must be qualified.
- Names shared by several modules get a module-qualified internal name and
  distinct C symbols (`a::helper` → `loi_fn_a__helper`). Names declared in only
  one module keep their original spelling and C symbols, so single-module
  programs are ABI-compatible. `main` and compiler intrinsics cannot be mangled;
  `extern flow ... as <symbol>` keeps its explicit C symbol.
- Imports must appear as top-level items. The standard library is explicit;
  there is no implicit prelude. Common import: `import "stdlib/std.loi"`.
- `open import "path.loi"` is the re-export form. It brings the imported
  module's `open` declarations into the importer's public surface, transitively,
  without creating a new declaration or changing the original C symbol.
  `sealed` declarations are never re-exported. `sealed import` is invalid, and
  cycles are errors exactly as for ordinary imports.
- Path imports are explicit and relative to the importing file (or absolute).
  There is no global search path. Package roots live at `stdlib/<package>.loi` and
  their internal files at `stdlib/<package>/*.loi`, so both broad and narrow imports
  use the same resolver that already handles `module::item`.
- **Logical imports:** `import std::fmt`, `import std::fmt as format`,
  `import std::{fmt, vec}` and `import std::{fmt as f, vec as v}` resolve to the
  narrow files `stdlib/std/fmt.loi`, `stdlib/std/vec.loi`, etc. The `stdlib/` directory is
  the nearest one found by walking ancestors of the importing file; after those
  ancestors, explicit library roots and the compiler installation's own
  `stdlib/` are tried. There is no cwd lookup, manifest or download. The local module name is the
  last segment (or group item) unless `as` overrides it; duplicate aliases,
  cycles and missing modules are errors. A bare package root is also supported:
  `import std` loads `stdlib/std.loi` and binds `std`, with `as` overriding the
  alias; its `open import` declarations define the exposed surface. No submodule
  aliases are created, so `std::fmt` still needs its own import.

- **Vendor logical imports:** `import vendor::raylib as Raylib`,
  `import vendor::{xcb, x11}` resolve to the narrow files
  `vendor/raylib.loi`, `vendor/xcb.loi`, etc. The `vendor/` directory is
  searched using the same ancestor walk as `stdlib/`. When a name exists in
  both `stdlib/` and `vendor/` at the same level, `stdlib/` wins (the nearest
  directory wins; within the same directory, `stdlib/` is preferred over
  `vendor/`). There are no built-in packages under `vendor/`; tests use temp
  fixtures. Explicit `import "path.loi"` stays supported with the rules above.

- **`@cfg` on imports:** Only `@cfg` is allowed on import declarations. Other
  attributes are a parse error. The `@cfg` condition is evaluated **before**
  resolving the import path. If the condition is inactive (and well-formed),
  the import is skipped entirely: the file is not read, no resolution happens,
  and no missing-file error is emitted. If the condition is active, the import
  resolves normally. If the `@cfg` is malformed (unknown key, wrong shape), it
  is not silently skipped; the checker reports a clear diagnostic and the
  import remains for error reporting. This allows mutually exclusive imports
  to share the same alias (only one is ever active), while two active imports
  with the same alias remain an error. Relative, absolute, grouped, `open`
  and aliased imports all work with `@cfg`. The import resolution cache
  includes the target and features, so changing `--target` or `--feature`
  correctly re-resolves imports.
- **Namespaces and scope:** every file is a module, and `import` binds a
  namespace, never bare names. After `import os` the only way to reach the
  package is `os::env("HOME")`; `env("HOME")` is rejected with `'env' is
  not in scope in module 'main'`. `import os as o` renames the namespace,
  `open import os` (or `open import "path.loi"`) brings the module's public items
  into unqualified scope, and `import os::env [as name]` binds one public item.
  `sealed` declarations never cross a module boundary, and a local `let`,
  parameter or loop variable shadows an imported name.
- **Item imports:** `import std::str::trim` binds `trim` only when no module file
  `stdlib/std/str/trim.loi` exists. The file form always wins, so adding a module
  never silently retargets an existing import of an item with the same spelling.
  The item must be a public declaration of the parent module
  (`stdlib/std/str.loi`); otherwise the diagnostic is `unknown module
  'std::str::trim'` and names the file it expected. Grouped imports apply the
  same rule per item, an item alias replaces the local name, and `open import`
  cannot re-export a single item because it has no module surface.
- Files listed together on the command line (`loi build a.loi b.loi`) form one
  compilation unit and see each other's declarations without imports; anything
  reached through an import stays namespaced.
- **Library roots (`--stdlib-dir DIR`):** a project outside the compiler repository
  can point directly at a library root, for example
  `loi check main.loi --stdlib-dir /path/to/loi/stdlib`. The flag is repeatable and
  roots are searched in order, **after** any nearer project `stdlib/` directory, so
  local declarations always win. A root must be a directory containing
  `<package>.loi` or `<package>/`. The compiler installation's own `stdlib/`
  (beside the running `loi`, or `LOI_STDLIB_DIR` when set) is the final
  fallback, so a standalone project or an editor running `loi check` can import
  `std`, `build` and other toolchain packages without copying them. This is an
  explicit equivalent of a compiler include path: there is still no cwd lookup,
  manifest or download. The older `--lib-dir` spelling remains accepted as an
  alias.
  Supported by `check`, `gen` and `build`; `--auto-c-source` also discovers shims
  from these roots.

---

## 14. Intrinsics and standard library

Compiler intrinsics (always available, cannot be redeclared):

| Intrinsic | Signature | Notes |
|---|---|---|
| `print` | `(<- [u8])` |
| `eprint` | `(<- [u8])` |
| `panic` | `(<- [u8])` |
| `print_int` | `(<- i8 \| i16 \| i32 \| i64 \| u8 \| u16 \| u32 \| u64)` |
| `printf` | `(<- [u8], ...)` | Formatted output; literal format string plus typed varargs |
| `format` | `(<- [u8], ...) => [u8]` | Build a formatted string with `{}` placeholders; a `[u8]` argument prints its bytes; allocates in caller `protect` |
| `fmt::` | `(<- [u8], ...) => [u8]` | Immediate `fmt::(...)` spelling of `format(...)`; allowed only as the direct argument of `print`, `eprint` or `panic` |
| `print_float` | `(<- f32 \| f64)` |
| `read_file` | `(<- [u8]) => [u8]` |
| `write_file` | `(<- [u8], <- [u8]) => bool` |
| `read_stdin` | `() => [u8]` |
| `read_line` | `() => [u8]` |
| `sqrt` `floor` `ceil` `fabs` | `(<- f64) => f64` |
| `pow` `fmod` | `(<- f64, <- f64) => f64` |
| `clock_time` | `() => i64` | Seconds since the Unix epoch; no C shim required |
| `sleep_ms` | `(<- i32)` | Sleep for whole milliseconds; negative values are a no-op |
| `len` | `([T]) => u64` |
| `zeroed` | `zeroed<T>() => T` | Valor zero explícito do tipo: `0`, `false`, slice nula, ponteiro nulo, shape/choice zerado. `zeroed<ptr<T>>()` exige `unsafe` ou `protect` |
| `view` | `(<- [T], <- u64, <- u64) => [T]` — zero-copy borrowed subslice |
| `callback` | `(<- flow) => callback(T, ...) => R` — C function pointer whose signature comes from the flow (section 15.6) |
| `give` | ownership transfer |
| `clone` | explicit duplicate |
| `alloc` | `(-> [T], T, u64)` inside `protect` |

### Clock helpers

- `clock_time()` returns seconds since the Unix epoch, or `-1` when the
  platform cannot provide a clock. Both backends lower it directly.
- `sleep_ms(<- millis)` sleeps for whole milliseconds; a negative duration is
  a no-op. `stdlib/os/time.loi` exposes `unix_time`/`sleep` over these
  intrinsics and needs no `_shim.c`.

### File, stdin and numeric output

- `read_file(<- path)` reads the whole file into arena memory. Paths and
  contents are byte slices, not C strings. A missing or unreadable file traps.
- `write_file(<- path, <- data)` writes the exact bytes and returns whether the
  write and close succeeded. It does not trap on ordinary I/O failure.
- `path_exists(<- path: [u8]) => bool` in `stdlib/os/file.loi` (also
  re-exported by `stdlib/os.loi`) checks a runtime byte-slice
  path through `loi_os_path_exists` in `stdlib/ffi_wrap.c`. A missing path is an
  ordinary `false`, not a trap; the build runner uses it to validate its cache.
- `read_stdin()` reads the rest of standard input, including newlines.
- `read_line()` reads one line without the terminating `\n` (and without a
  trailing `\r`).
- `read_file`, `read_stdin` and `read_line` allocate. Call them inside a
  `protect` block, and do not let their result escape that block.
- `read_stdin()` reads until EOF. Framed protocols need `stdlib/stdio.loi`
  instead, below.
- `print` and `eprint` write exactly the bytes supplied. Neither appends a
  newline; add `"\n"` explicitly when one is wanted.
- `print_int` writes only the digits: no newline and no padding. It accepts any
  integer width and prints unsigned widths unsigned.
- `print_float` writes the shortest decimal that round-trips to the same
  value (`0.1`, `1`, `1.5`). To separate values, print a literal:
  `print_int(n) print(" ")`.

### Formatted output

`printf(fmt, ...)` lowers to C `printf`. The first argument must be a string
literal: the checker parses its conversions and accepts exactly one value per
conversion. Supported conversions are `d i u x X o f F e E g G a A s c` and
`%%`; flags, numeric width/precision and length modifiers are forwarded to C.
Dynamic `*` width/precision is rejected because it would consume an extra
vararg that Loi cannot type-check.

`d`, `i` and `c` accept integers; `u`, `x`, `X` and `o` accept integers; the
floating conversions accept floats; `s` accepts a string literal or `cstr`.
Every vararg is cast to the C type its conversion reads, so conversions stay
well-defined; use `ll` for 64-bit values:

```loi
flow main {
    n: i32 <- 42
    big: i64 <- 9000000000
    printf("n=%d big=%lld f=%.2f s=%s pct=100%%\n", n, big, 0.1, "ok")
}
```

`format(template, ...)` uses `{}` placeholders with `{{`/`}}` escapes and
returns a byte slice allocated in the caller's `protect` region. When the bytes
are consumed immediately, write `fmt::(...)` instead:

```loi
flow show {
    print(fmt::("minha idade {}", 7))
}
```

`fmt::(...)` has the same parser, placeholders and arity checks as
`format(...)`, but it is legal only as the direct argument of `print`, `eprint`
or `panic`; use `format(...)` inside `protect` everywhere else. Because `print`
writes the bytes at once, this form does not add a newline and does not require
`protect`.

```loi
protect {
    mut data: [u8] <- read_file("input.bin")
    if not write_file("copy.bin", data) {
        panic("write failed\n")
    }
}
print_int(42)
print(" ")
print_float(0.1)
print("\n")
```

### Deterministic stdio byte I/O

`stdlib/stdio.loi` is an explicit library for byte-oriented protocols. Import
it; the C11 backend links `stdlib/ffi_wrap.c`. LLVM evolution is paused; the
existing LLVM tests pass `--c-source stdlib/ffi_wrap.c` where needed:

```loi
import "stdlib/stdio.loi"

open flow echo_one_frame
    => i32
{
    protect {
        mut body: [u8]
        alloc(-> body, u8, 5)
        got <- read_exact(<-> body)
        if got != 5 {
            => 1
        }
        written <- write_all(body)
        if written != got {
            => 1
        }
        flush()
    }
    => 0
}
```

```sh
loi build main.loi -o main --c-source stdlib/ffi_wrap.c
loi build main.loi --backend llvm -o main-llvm
```

- `read_exact(<-> data) => i64` fills `data`, stopping when it is full, at
  EOF, or on error. It returns the byte count, or `-1` on error. A short
  non-negative result means EOF arrived before the buffer was full.
- `write_all(<- data) => i64` writes all bytes to standard output and
  returns the byte count, or `-1` on error.
- `flush()` flushes standard output. Call it before waiting for the next
  request, because C stdio buffers output when stdout is a pipe.

All three flows use the same C `FILE*` streams as `print`, `printf` and
`read_line`; do not mix them with the raw descriptors from `stdlib/os.loi` or
`stdlib/net.loi` on the same stream. A realistic LSP-style frame echo is
`examples/stdio_frames.loi`; `Content-Length: 0` is that demo's shutdown
sentinel.

### Base64

`stdlib/encoding/base64.loi` encodes and decodes RFC 4648 Base64 entirely in
Loi; it needs no C shim. Both flows allocate their result in the caller's
`protect` region. Decoding rejects non-alphabet bytes, misplaced padding and
lengths that are not a multiple of four.

```loi
import "stdlib/base64.loi"

open flow encode_then_decode
    => i32
{
    protect {
        encoded <- encode("worker")
        decoded <- base64::decode(encoded)
        if decoded != "worker" {
            => 1
        }
    }
    => 0
}
```

`encode` / `decode` work from `stdlib/encoding/base64.loi` or the
`encoding` root; `base64::encode` / `base64::decode` are the short names after
importing the facade. Both files default to the module alias `base64`, so import
only one of them in a given module.

### JSON documents

`stdlib/json.loi` parses and serializes JSON in pure Loi, with no shim. It uses a
node table plus a byte arena for decoded strings; node handles are indices into
the document, not pointers.

```loi
import "stdlib/json.loi"

open flow request_method
    <- request: [u8]
    => bool
{
    protect {
        mut doc: JsonDoc
        ok <- parse(request, -> doc)
        if not ok {
            => false
        }
        root <- json_root(<- doc)
        method <- object_get(<- doc, root, "method")
        print(json_string(<- doc, method))
        print("\n")
    }
    => true
}
```

- `parse(<- text, -> doc) => bool` returns `false` on malformed input or
  trailing bytes. It clones the input and allocates tables, so call it inside
  `protect`. After a failed parse, `json_root(<- doc)` is `-1`.
- `kind(<- doc, <- node) => JsonKind` reports `Null`, `Bool`, `Number`,
  `String`, `Array` or `Object`; invalid handles report `Null`.
- `json_bool`, `json_string` and `number_text` read scalar nodes. Strings
  are decoded from `\"`, `\\`, `\/`, `\n`, `\r`, `\t`, `\b`, `\f` and `\uXXXX`
  (including surrogate pairs) to UTF-8; numbers keep their raw lexeme, and
  `number_i64` returns the integral part truncated toward zero.
- `array_len` / `array_get` walk arrays, and `object_get` finds a
  member by decoded key. Both accessors return `-1` on a miss; object order is
  preserved.
- `stringify(<- doc) => [u8]` emits compact JSON with decoded strings and
  raw numbers. Every control byte in a string or key is escaped, including
  bytes below `0x20` as `\u00XX`. It allocates, so call it inside `protect`.

A realistic `initialize` request decoder is `examples/json_rpc.loi`.

#### Building JSON

The same `JsonDoc` can be built value by value instead of parsed:

```loi
import "stdlib/json.loi"

open flow reply
    => i32
{
    protect {
        mut doc: JsonDoc
        new(-> doc)
        root <- new_object(<-> doc)
        items <- new_array(<-> doc)
        value <- new_i64(<-> doc, -7)
        array_push(<-> doc, items, value)
        object_set(<-> doc, root, "items", items)
        set_root(<-> doc, root)
        print(stringify(<- doc))
    }
    => 0
}
```

- `new(-> doc)` starts an empty document. `set_root(<-> doc, <- node)`
  chooses the node serialized by `stringify`.
- Constructors return node handles: `new_null`, `new_bool`,
  `new_i64`, `new_u64`, `new_number` (a raw lexeme such as
  `"1.25e2"`), `new_string`, `new_array` and `new_object`.
- `array_push(<-> doc, <- array, <- value)` appends to an array;
  `object_set(<-> doc, <- object, <- key, <- value)` adds or replaces a
  field. Keys and strings are copied into the document's string arena.
- Builder numbers are stored in that arena too, so `number_text` and
  `number_i64` work on built nodes exactly as on parsed ones.
- `new_i64` / `new_u64` call `i64_to_bytes` / `u64_to_bytes`, so any
  flow that creates a number needs `protect`.

`examples/json_builder.loi` builds a diagnostics summary with every constructor.

### JSON-RPC over stdio

`stdlib/jsonrpc.loi` combines the two previous blocks into a minimal JSON-RPC 2.0
transport: `stdlib/stdio.loi` supplies the framing and `stdlib/json.loi` validates the
payload. It still needs the stdio shim at link time:

```loi
import "stdlib/jsonrpc.loi"

open flow serve_one
    => bool
{
    protect {
        mut body: [u8]
        if not read_frame(-> body) {
            => false
        }
        mut request: JsonRpcRequest
        if not parse_request(body, -> request) {
            send_error(0, -32700, "Parse error")
            => true
        }
        if eq(request.method, "shutdown") {
            send_result(request.id, "null")
            => false
        }
        send_result(
            request.id,
            "{\"capabilities\":{\"textDocumentSync\":1,\"publishDiagnosticsProvider\":true,\"completionProvider\":{\"resolveProvider\":false,\"triggerCharacters\":[\".\",\":\"]}}}"
        )
    }
    => true
}
```

- `read_frame(-> body) => bool` reads one `Content-Length` frame. It
  returns `false` on EOF, a malformed header, or a zero-length frame (the
  shutdown sentinel); `body` lives in the caller's `protect` region.
- `parse_request(<- body, -> request) => bool` fills a
  `JsonRpcRequest` with `doc: JsonDoc`, `id: i64`, a borrowed `method: [u8]` and
  `has_id: bool`. It rejects malformed JSON, a non-object root, a version other
  than `"2.0"`, and a missing or wrongly typed `method`. `id` is optional:
  notifications leave `has_id` false and `id` zero. Both `doc` and `method` stay
  live until `protect` ends.
- `send_result(<- id, <- result)` and
  `send_error(<- id, <- code, <- message)` write a framed, flushed
  response. `result` is raw JSON copied verbatim; `message` must not need
  escaping.
- `send_notification(<- method, <- params)` writes a framed message
  with no `id`, so the client sends no reply. `method` must not need escaping
  and `params` must be a complete JSON value (`"{}"` when empty).

All allocating flows require the caller's `protect`. The complete
initialize/shutdown/diagnostics server is `examples/lsp_server.loi`; build it
with `loi build examples/lsp_server.loi -o lsp_server --c-source stdlib/ffi_wrap.c`.

### LSP diagnostics

`stdlib/lsp.loi` bridges the compiler's structured diagnostics to LSP. Pair it
with `stdlib/process.loi` so the server can run the check itself:

```loi
import "stdlib/lsp.loi"
import "stdlib/process.loi"

// Inside `protect`, with `uri` and `path` from the didOpen document:
guard child <- spawn_args(compiler, args) {
    publish_diagnostics(uri, stderr(child))
}
```

Set `LOI_COMPILER` (default `loi`) to choose the compiler binary. The compiler
writes its JSON to stderr; a clean check writes `[]`. `initialize` answers
with `textDocumentSync: 1` (full-document), `publishDiagnosticsProvider: true`,
the `completionProvider` object shown in the example above,
`hoverProvider: true`, `definitionProvider: true` and the
`signatureHelpProvider` object shown in `examples/lsp_server.loi`.
`didOpen` and `didChange` call `write_document(shadow, text)` from
`stdlib/lsp.loi` (link `--c-source stdlib/ffi_wrap.c`) before checking, so diagnostics
follow the editor buffer without overwriting the client's file. The server
chooses `shadow` as a hidden `.loi-lsp-<hash>.loi` file in the document's own
directory, which keeps relative imports valid, and removes it with
`remove_document(shadow)` after the check. A `didSave` with no text only
reads the file on disk.

`cargo build` ships the server as the separate `loi-lsp` executable, following
the `clang`/`clangd` model. It is a stdio language server; the launcher compiles
and caches `examples/lsp_server.loi` on first use and hands `LOI_COMPILER` to
the server so both binaries use the same compiler.

`publish_diagnostics(<- uri, <- diagnostics_json)` emits
`textDocument/publishDiagnostics`. Compiler spans are 1-based while LSP uses
0-based lines and characters, so both are decremented; severity strings map
`error` -> 1, `warning` -> 2 and `note` -> 3. The notification is assembled
with the JSON builder, so messages and the URI are escaped by `stringify`;
empty or malformed input publishes an empty `diagnostics`
array, clearing previous markers. It allocates, so callers need `protect`.

A clean check can still print `warning` diagnostics for bindings that are never
read. Their canonical messages are `unused variable 'name'`, `unused loop
variable 'name'` and `unused guard binding 'name'`; `_` and parameters are
quiet. Warnings do not change the exit status, so JSON output may contain a
warning while `check` still exits 0. When a diagnostic has a `help` field, the
LSP message is `message: help`, for example
`unknown variable 'missng': did you mean 'missing'?`.

Compiler diagnostics are colored by default, even when stderr is redirected.
`--color never` and a non-empty `NO_COLOR` turn colors off; `--color auto`
restores terminal-only detection. On Windows the compiler enables
`ENABLE_VIRTUAL_TERMINAL_PROCESSING` before writing the first escape, so
`cmd.exe` and PowerShell render the colors instead of the raw sequences. Every
diagnostic keeps its source location and, when available, a `help` suggestion
appended to the LSP message.

Runtime traps use the same visual language. A checked arithmetic, indexing or
`panic` failure prints `error: MESSAGE` (or `panic: MESSAGE`) followed by
`--> file:line:column`, with the compiled source path and 1-based position.
Runtime colors follow `CLICOLOR_FORCE`, `NO_COLOR` and terminal detection:
redirected stderr stays plain, unlike compiler diagnostics. The LLVM backend
prints the same text without ANSI codes, because textual IR cannot enable
virtual-terminal processing on Windows.

### Editor completion

`loi complete FILE --line N --column N [--stdlib-dir DIR]...` prints a compact
JSON array of `{"label":"name","kind":5,"detail":"variable"}` objects on
standard output. `--line` and `--column` are 1-based, matching compiler
diagnostics; LSP clients send 0-based positions and add one. The output order
is deterministic: by `kind`, then by `label`. Both flags are required and must
be positive; misuse exits 2 with a message on stderr.

Candidates come from the same module loader, `ModuleView` scope and export
index as `check` and `semantic-info`. `alias::` lists only that module's
visible exports; a plain `import` contributes no unqualified names; and an
unqualified name draws on the document's own declarations, its explicit
`import pkg::item` bindings and the transitive exports of `open import`.
Lexical candidates (keywords, intrinsics and locals) are merged in so an
incomplete buffer still completes.

`stdlib/lsp.loi` adds `read_document(path)` and
`send_completion(id, completion_json)`. The first reads a buffer previously
written with `write_document`; the second translates the compiler array into
`textDocument/completion` with `isIncomplete: false`. Both need `protect`.
`examples/lsp_server.loi` caches the `didOpen` / `didChange` text separately from
the short-lived check shadow, answers `textDocument/completion` from that cache,
and removes it on `textDocument/didClose`.

### Editor information

`loi lsp-info FILE --kind KIND [--line N --column N] [--uri URI] [--new-name NAME]`
answers editor queries from the source buffer. `KIND` is one of `hover`,
`definition`, `signature`, `references`, `prepareRename`, `rename`,
`documentSymbol`, `semanticTokens`, `inlayHint` or `foldingRange`.
Position-based kinds require `--line` and `--column` (1-based). `rename`
requires `--new-name`. `--uri` is echoed in location-bearing results.

The command prints one compact JSON LSP result: hover returns markdown contents,
definition/references return locations, signature returns signature help,
rename returns a workspace edit, documentSymbol/semanticTokens/inlayHint/foldingRange
return their respective arrays/objects. Unknown or unresolved positions return
valid empty results rather than an error.

`loi semantic-info FILE --kind KIND --line N --column N [--buffer FILE] [--uri URI]
[--stdlib-dir DIR]...` answers `completion`, `hover`, `definition` and `signature`
from the compiler's module resolver instead of the raw token stream. `FILE` is
the document path, so relative imports keep their original anchor even when
`--buffer FILE` supplies unsaved editor text; `--stdlib-dir` adds logical import
roots. Valid imports are preserved while the rest of the buffer is incomplete,
and only `open` exports are offered for qualified names. Hover includes `///`
docs, definition points at the real exporting file, and signature help reports
`activeParameter`. Other kinds are forwarded to `lsp-info`.

The language server adds one to LSP's 0-based positions before calling the CLI.
It decodes `%XX` escapes from `file://` URIs and removes the extra slash before a
Windows drive. The server never writes to the client's path; it runs checks on a
hidden shadow and keeps the edited buffer in its own cache.

### Process spawning

`stdlib/process.loi` runs external programs and captures both output streams. It is
backed by `stdlib/ffi_wrap.c`, which uses `fork` and `/bin/sh -c`, redirects the
child's stdout and stderr to temporary files before `exec`, and reaps the child
with `waitpid`. Temporary files avoid the classic pipe deadlock on large output.
A `Process` is a linear resource: put it in a `guard` block and the
convention-named `process_release` flow frees the captured buffers on every exit
path.

```loi
import "stdlib/process.loi"

open flow run
    => i32
{
    guard child <- spawn("printf hello; printf oops >&2; exit 3") {
        print(stdout(child))
        print(stderr(child))
        print_int(exit_code(child))
    }
    => 0
}
```

- `spawn(<- command: [u8]) => Process` runs a raw shell command. Prefer
  `spawn_args(<- program: [u8], <- args: [[u8]]) => Process` when any
  part comes from user input: it single-quotes the program and every argument,
  escaping embedded `'` as the shell's `'\''` sequence.
- `ok(<- process) => bool` reports whether a handle is valid. A missing
  program is not a handle failure: `/bin/sh` starts and reports the usual exit
  status 127 or 126.
- `stdout_len` / `stderr_len` return the captured byte counts.
  `read_stdout(process, <-> data)` and `read_stderr` copy into a
  caller-owned buffer and return the full length; `stdout(process)` and
  `stderr(process)` allocate that buffer in the caller's `protect`
  region and return it.
- `exit_code(<- process) => i32` is the exit status, `128 + signal` for
  a signalled child, or `-1` when no handle was created.
- `env(<- name: [u8]) => [u8]` in `stdlib/os.loi` reads a runtime environment
  variable into a `protect`-owned byte slice; an unset name yields an empty
  slice. It is useful for locating the program to run.

Build with `loi build main.loi -o main --c-source stdlib/ffi_wrap.c`. A realistic runner is
`examples/process_run.loi`.

### Library modules

Every library file is imported explicitly with the canonical `import` form.
Each file is a module (§13); items may be named unqualified or as
`module::item`.

The official libraries are packages, not a flat pile of files. A package root
re-exports the public declarations of its internal files with `open import`;
importing the root is a convenience, and importing an internal file is the
narrow dependency. Old flat paths remain as compatibility facades and resolve
to the same declarations and C symbols.

| Package root | Internal files | C shim |
|---|---|---|
| `stdlib/core.loi` | `core/option.loi`, `core/result.loi`, `core/cmp.loi`, `core/mem.loi`, `core/ops.loi` | none |
| `stdlib/std.loi` | `std/num.loi`, `std/convert.loi`, `std/str.loi`, `std/vec.loi`, `std/slice.loi`, `std/map.loi`, `std/hash.loi`, `std/crc32.loi`, `std/random.loi`, `std/ctype.loi`, `std/fmt.loi`, `std/color.loi`, `std/debug.loi`, `std/iter.loi`, `std/meta.loi`, `std/bytes.loi` | none |
| `stdlib/runtime.loi` | `runtime/arena.loi`, `runtime/panic.loi`, `runtime/hooks.loi` | none today |
| `stdlib/math.loi` | `math/const.loi`, `math/generic.loi`, `math/float.loi`, `math/integer.loi` | none |
| `stdlib/os.loi` | `os/env.loi`, `os/time.loi`, `os/file.loi`, `os/path.loi` | C11: `stdlib/ffi_wrap.c` for env/file/cache; LLVM implements env/file directly; time uses intrinsics |
| `stdlib/net.loi` | `net/address.loi`, `net/socket.loi`, `net/tcp.loi`, `net/udp.loi` | C11: `stdlib/ffi_wrap.c`; LLVM implements TCP directly |
| `stdlib/encoding.loi` | `encoding/base64.loi`, `encoding/json.loi`, `encoding/jsonrpc.loi` | C11: `stdlib/ffi_wrap.c` only for JSON-RPC I/O; LLVM implements stdio; base64 is pure |
| `stdlib/lsp.loi` | `lsp/protocol.loi`, `lsp/shim.loi` | `stdlib/ffi_wrap.c`, plus stdio via JSON-RPC |

Dependency direction: `core` imports nothing from the other packages; `std`
may depend on `core`; `runtime` is independent; `os` may use `core`/`runtime`;
`net` may use `core`/`os`; `encoding` uses `std`/`os/stdio`; `lsp` uses
`encoding`/`std`. Bindings under `vendor/` are separate packages, not stdlib.

Library names use the short spelling because the module already supplies the
namespace (`str::trim`, `vec::new`, `json::parse`). The remaining prefixes are
not redundant: `len`, `view` and `clone` are intrinsic or reserved
(`vec::size`, `vec_view`, `slice_view`), `str_len`/`str_find`/`str_reverse`
avoid the intrinsic and the `vec`/`slice` names, `iter_len`/`map_str_len` avoid
`len` and `std::str_len`, `json_root`/`json_bool`/`json_string` plus
`hash_str`/`hash_u64` avoid local, module and type names, `result_unwrap`
avoids `option::unwrap` in the `core` root, `crc32_bytes` avoids `hash::bytes`,
and `file_release`/`process_release`/`tcp_stream_release` follow the checker's
`<shape>_release` cleanup convention. Names shared by two packages (`new` in
`std::vec`/`json`, `assert` in `std`/`runtime`, `eq` in `core`/`std`, `none` in
`option`/`hooks`, `ok` in `result`/`process`, `clamp_f64` in `std`/`math`) are
still resolved by the module: a program that opens both packages must qualify
them, for example `vec::new` or `std::assert`.

| File | Helpers | Needs a shim? |
|---|---|---|
| `stdlib/std.loi` | `min_i32`, `max_i32`, `abs_i32`, `clamp_i32`, `min_f64`, `max_f64`, `abs_f64`, `clamp_f64`, `i64_to_bytes`, `u64_to_bytes`, `str_len`, `eq`, `starts_with`, `str_find` | no; conversions need `protect` |
| `stdlib/math.loi` | `MATH_PI`, `MATH_E`, `MATH_TAU`, `math_factorial`, generic `min<T>` / `max<T>` / `clamp<T>` / `sum<T>`, `lerp`, `smoothstep`, `deg_to_rad`, `rad_to_deg`, `hypot`, `near`, `sign_i32`, `gcd_u64`, `pow_u64`, `dot_f64` | no |
| `stdlib/ctype.loi` | `is_digit`, `is_upper`, `is_lower`, `is_alpha`, `is_alnum`, `is_hex_digit`, `is_space`, `is_ascii`, `to_lower`, `to_upper`, `hex_value`, `parse_u64`, `count_digits`, `equals_ignore_case` | no |
| `stdlib/core.loi` | `Option<T>`, `Result<T, E>`, `eq<T>`, `lt<T>`, `clamp_u64`, `max_u64`, `zeroed_bytes`, `fill_u8`, `copy_u8`, `is_power_of_two_u64`, `next_power_of_two_u64`, `saturating_sub_u64` | no; `zeroed_bytes` needs `protect` |
| `stdlib/runtime.loi` | `arena_bytes`, `filled_bytes`, `runtime_panic`, `assert`, `assert_i64_eq`, `RuntimePhase`, `RuntimeHooks`, `none`, `with_shutdown`, `wants_setup`, `wants_shutdown` | no; arena flows need `protect` |
| `stdlib/option.loi` | `Option<T>`, `none<T>`, `some<T>`, `is_some<T>`, `is_none<T>`, `get_or<T>`, `unwrap<T>` | no; cloning slice payloads needs `protect` |
| `stdlib/result.loi` | `Result<T, E>`, `ok<T, E>`, `err<T, E>`, `is_ok<T, E>`, `is_err<T, E>`, `unwrap_or<T, E>`, `result_unwrap<T, E>`, `unwrap_err<T, E>` | no; cloning slice payloads needs `protect` |
| `stdlib/vec.loi` | `Vec<T>`, `new<T>`, `size<T>`, `capacity<T>`, `is_empty<T>`, `get<T>`, `set<T>`, `push<T>`, `pop<T>`, `find<T>`, `from_slice<T>`, `vec_view<T>`, `as_slice<T>`, `reserve<T>`, `clear<T>`, `reverse<T>`, `sort<T>`, `binary_search<T>` | no; `new<T>` needs no `protect`, growing flows do |
| `stdlib/slice.loi` | `slice_view<T>`, `slice_len<T>`, `slice_is_empty<T>`, `slice_get<T>`, `first<T>`, `last<T>`, `slice_find<T>`, `equals_u8`, `slice_clone<T>`, `slice_copy<T>`, `slice_reverse<T>` | no; allocators need `protect` |
| `stdlib/string.loi` | `STRING_MAX_LEN`, `is_ascii_space`, `trim`, `concat`, `str_reverse`, `repeat`, `count`, `index_of`, `contains`, `str_len`, `eq`, `starts_with`, `str_find` | no; owned results need `protect` |
| `stdlib/std.loi` (fmt/color/debug/iter) | `label`, `line`, `parens`, `paint`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`, `black`, `bold`, `dim`, `italic`, `underline`, `rgb`, `reset`, `styled`, `assert`, `expect_i64_eq`, `expect_u64_lt`, `iter_len<T>`, `sum_u64`, `any_i64`, `all_positive_i64` | no; every styled string needs `protect` |
| `stdlib/hash.loi` | `HASH_OFFSET`, `HASH_PRIME`, `bytes_seeded`, `bytes`, `hash_str`, `u64_seeded`, `hash_u64`, `pair_u64` | no |
| `stdlib/crc32.loi` | `CRC32_POLY`, `CRC32_INIT`, `CRC32_XOROUT`, `CRC32_TABLE`, `update`, `extend`, `crc32_bytes` | no |
| `stdlib/sha256.loi` | `sha256`, `sha256_str` | yes (`alloc` for digest/workspace) |
| `stdlib/crypto/aes.loi` | `aes128_encrypt_block`, `aes128_decrypt_block` | yes (`alloc` for state/key schedule) |
| `stdlib/crypto/hmac_sha256.loi` | `hmac_sha256` | yes (`alloc` for pads/digest) |
| `stdlib/encoding/hex.loi` | `encode`, `decode` | yes (`alloc`) |
| `stdlib/collections/queue.loi` | `ByteQueue`, `byte_queue_*` | yes (`alloc` on new) |
| `stdlib/collections/intset.loi` | `IntSet`, `intset_*` | yes (`alloc` on new) |
| `stdlib/std/bytes.loi` | `starts_with`, `ends_with`, `index_of`, `eq`, `clone_bytes` | `clone_bytes` allocates |
| `stdlib/map.loi` | `IntMap<V>`, `StrMap<V>`, `int_new<V>`, `int_len<V>`, `int_capacity<V>`, `int_contains<V>`, `int_get<V>`, `int_get_or<V>`, `int_lookup<V>`, `int_set<V>`, `int_remove<V>`, `int_clear<V>`, and the matching `str_*` flows (`str_len` is spelled `map_str_len` to avoid the `std/str` name) | no; mutators need `protect` |
| `stdlib/random.loi` | `Rng`, `rng_new`, `rng_state`, `next_u64`, `next_u32`, `below_u64`, `pick<T>`, `shuffle<T>`; a zero seed uses `RNG_FALLBACK_SEED` | no |
| `stdlib/os.loi` | `pid`, `unix_time`, `sleep`, `has_env`, `env`, `env_i32`, `errno`, `exit`, `File`, `open_read`, `open_write`, `read`, `write`, `file_release`, `is_absolute`, `file_name`, `parent`, `extension` | C11 uses `stdlib/ffi_wrap.c` for env/file/cache; LLVM implements env/file; time uses intrinsics; paths are pure; `env` needs `protect` |
| `stdlib/net.loi` | `NetIpv4Result`, `ipv4`, `ipv4_octet`, `port_is_valid`, `parse_ipv4`, `tcp_connect`, `close`, `send`, `recv`, `TcpStream`, `stream_connect`, `stream_send`, `stream_recv`, `tcp_stream_release`, `UdpEndpoint`, `endpoint`, `endpoint_port`, `endpoint_is_broadcast`, `endpoint_is_loopback` | C11 uses `stdlib/ffi_wrap.c` for TCP; LLVM implements TCP; address/UDP helpers are pure |
| `stdlib/stdio.loi` | `read_exact`, `write_all`, `flush` | C11 uses `stdlib/ffi_wrap.c`; LLVM implements all three |
| `stdlib/encoding/base64.loi` | `encode`, `decode` | no; results need `protect` |
| `stdlib/json.loi` | `JsonKind`, `JsonDoc`, `parse`, `json_root`, `kind`, `json_bool`, `json_string`, `number_text`, `number_i64`, `array_len`, `array_get`, `object_get`, `stringify`, `new`, `new_null`, `new_bool`, `new_i64`, `new_u64`, `new_number`, `new_string`, `new_array`, `new_object`, `array_push`, `object_set`, `set_root` | no; parsing, building and stringifying need `protect` |
| `stdlib/jsonrpc.loi` | `JsonRpcRequest`, `read_frame`, `parse_request`, `send_result`, `send_error`, `send_notification` | `stdlib/ffi_wrap.c`; all flows need `protect` |
| `stdlib/lsp.loi` | `publish_diagnostics`, `write_document`, `remove_document` | `stdlib/ffi_wrap.c` via `jsonrpc.loi`, plus `stdlib/ffi_wrap.c` for shadow-file writes; needs `protect` |
| `stdlib/process.loi` | `Process`, `spawn`, `spawn_args`, `ok`, `stdout_len`, `stderr_len`, `read_stdout`, `read_stderr`, `stdout`, `stderr`, `exit_code`, `process_release` | `stdlib/ffi_wrap.c`; use it with `guard` |

`stdlib/std/fmt.loi` exposes `label`, `line` and `parens` as its public names.
`stdlib/std/color.loi` does the same with `paint`, `red`, `green`, `yellow`,
`blue`, `magenta`, `cyan`, `white`, `black`, `bold`, `dim`, `italic`,
`underline`, `rgb`, `reset` and `styled`. Its helpers wrap text in SGR
sequences (`\x1b[…m` plus a reset) and allocate in the caller's `protect`; they
never inspect the terminal, so `NO_COLOR` and redirection stay the caller's
decision. A narrow import makes the module the context, so `import std::fmt`
allows `fmt::line(...)` and `import std::color` allows `color::green(...)`.
Broad package roots re-export the same short names, so `std::line(...)` and
`std::green(...)` work after importing `stdlib/std.loi`.

The short spelling covers the narrow modules across `stdlib/`: `import std::vec`
offers `vec::new`, `vec::size`, `vec::push` and friends, `import core::option`
offers `option::some`/`option::unwrap`, and `import math::generic` offers
`min`/`max`/`clamp`/`sum`. The old prefixed duplicates were removed, so each
operation has exactly one public name. A few names keep their prefix because
it is not redundant: `len` is a compiler intrinsic (`vec::size` is used
instead), `view` and `clone` are reserved, the checker derives `guard` cleanup
names as `<shape>_release` (hence `file_release`, `process_release` and
`tcp_stream_release`), and `bytes`, `copy`, `root`, `state`, `crc32::bytes`
plus `map::str_len`/`contains` would collide in a broad root or with local
names in another module. Short names join the program-wide declaration
namespace, so import only the narrow modules whose names you intend to use.

`stdlib/math.loi` and `stdlib/ctype.loi` are pure Loi: the math module uses generic
flows and a `comptime flow` for factorials. Documented library flows and their
shapes are `open` so generated headers can expose them; internal helpers stay
`sealed`. An exported allocator still needs a caller's `protect` region — Loi
callers are checked, and foreign callers follow the same contract.
`stdlib/option.loi` and `stdlib/result.loi` provide the official optional and
error-carrying values. `Option<T>` is a shape with `present: bool` and a `value: T`
field; `Result<T, E>` adds `ok: bool` and an `error: E` field. They stay shapes
for compatibility with their helper flows, which clone `T` for any type. The
unselected field is zero-initialized and must be read only through
`get_or`, `unwrap`, `unwrap_or`, `result_unwrap` or
`unwrap_err`; the last three abort with a flow-naming message. The
constructors clone their input, so a `protect` region is required when `T` or
`E` contains slices. See `examples/options_results.loi`.
`stdlib/vec.loi` and `stdlib/slice.loi` are pure Loi; `Vec<T>` stores cloned values,
so `clone<T>` must be available — including recursive deep clones for `T` that
contain slices. Search flows declare `T: Eq` and ordering flows such as
`sort<T>` declare `T: Clone + Ord`, so both work with whole composite
values; see `examples/ordering.loi`. The arena keeps older growth blocks until
`protect` ends, so
pre-size with `reserve<T>` when the final length is known to avoid repeated
growth and its peak memory. `stdlib/string.loi` returns owned `[u8]` values, so
its transforming flows need the caller's `protect`; its queries do not.
`repeat` rejects an overflowing count with a flow-naming error.
`stdlib/hash.loi` is pure: it implements 64-bit FNV-1a, hashes `u64` values as
little-endian bytes, and needs no `protect`. `stdlib/crc32.loi` is also pure:
`comptime` flows generate a 16-entry reflected nibble table stored as a static
slice. `update` folds raw chunk state, while `extend` continues an
already finalized CRC in the same way as zlib's `crc32(crc, buf)`.
`stdlib/map.loi` provides `IntMap<V>` and `StrMap<V>` with linear scans and
value-only generics: `V` must be cloneable (recursive deep clone covers values
that contain slices). `StrMap<V>` stores byte keys in one contiguous arena
buffer, so no slice-of-slices value is formed. Mutations need the caller's
`protect`. `int_get` / `str_get`
abort on a missing key with a flow-naming message; prefer `map_*_get_or` for a
fallback value or `map_*_lookup` for a `found` status plus a default, both of
which scan the map once. `stdlib/random.loi` is a pure, seeded xorshift64*
generator with `u64` / `u32` draws, bounded draws, picking and in-place
Fisher–Yates shuffling; it needs no `protect`, is not cryptographically secure,
and replaces a zero seed with the nonzero `RNG_FALLBACK_SEED`. Loi has no
character literals, so byte queries use numeric values while substring queries
use string slices.
`stdlib/os.loi`, `stdlib/net.loi` and `stdlib/stdio.loi` are
thin bindings. Their `extern flow` declarations call libc symbols directly or
through the single manual wrapper `stdlib/ffi_wrap.c`:

```sh
loi build main.loi -o main --c-source stdlib/ffi_wrap.c
```

C11 is the reference backend and the active evolution path; the LLVM backend is
paused until C11 is complete.

They also provide linear handles for `guard`: `File` from `stdlib/os.loi` has
`open_read`, `open_write`, `read`, `write` and `file_release`;
`TcpStream` from `stdlib/net.loi` has `stream_connect`, `stream_send`,
`stream_recv` and `tcp_stream_release`. Both release flows are `open`, so
the implicit call inserted by `guard` works in the importing module. Handles
own integer descriptors only; no foreign pointer type enters ordinary Loi
values. Read buffers passed with `<->` must be owned by an active `protect`
region. The wrapper is not part of the closed intrinsic set. `process`, `lsp`,
`encoding/jsonrpc` and `build/cache` need `stdlib/ffi_wrap.c` on the C11 path.
A runnable example is `examples/handles.loi`.

### Generated C headers

`loi gen FILE -o FILE.c --emit-h FILE.h` (and the same option on `loi build`)
writes a self-contained C11 header. Its include guard comes from the header
file name, so two headers can be included in one translation unit. The header
defines `LoiSlice`, visible marks, choices and shapes in dependency order, and
prototypes for visible flows; every declaration is guarded and the prototype
block is wrapped in `extern "C"` for C++ callers. The matching flow definitions
in the generated `.c` have external linkage; sealed flows stay internal and do
not appear in headers. A generated `.c` can be linked with C code that includes
one or more generated headers without duplicate type definitions.

### LLVM IR (opt-in)

C11 is the reference implementation, regression oracle and active backend.
LLVM parity is being restored in phases, starting with `async flow`/`await`.
A broad subset is emitted as real LLVM textual IR:

```sh
loi gen FILE --emit-llvm-ir FILE.ll
loi build FILE --backend llvm -o program
```

`--backend` is build-only and accepts `c` (the default) or `llvm`. The LLVM
path supports integer, floating-point and boolean scalars, flow calls,
`if` / `while` / `for ... in ...`, compound assignment, short-circuit `and` /
`or`, and the `print`, `printf`, `format`, `fmt::`, `read_line`, file,
math and clock intrinsics. `format` and `fmt::` use the same template parser as
C11, measure with `snprintf` and allocate the returned `[u8]` in the caller's
`protect` region. Slices use the C ABI layout `{ ptr, i64 }` (`void* data`,
`size_t len`) and support slice literals, `<- [T]` parameters, `len`, `xs.len`,
checked indexing and index assignment, `alloc(-> xs, T, n)` inside `protect`,
byte-slice `print` / `eprint` / `panic`, `view`, `foreach`, and structural
`==` / `!=` / `<` / `>` comparisons. `protect` saves and restores the bump-arena
top exactly as in C11.

Shapes with scalar fields and fixed-layout slices lower to LLVM structs:
literals construct them with `insertvalue`, fields are read with
`extractvalue`, defaults are applied, and both `->` and `<->` parameters pass a
pointer to the caller's place, matching C11 even when the callee replaces the
whole value. Uninitialized typed bindings are lowered to a zero value and may
be used as `->` targets. Marks are `i32` variant indices; choices are tagged
`{ i32 tag, [N x iW] payload }` aggregates with checked payload reads, and
file-scope constants of those types become internal globals. Generic choices
with payload are monomorphized before lowering, including slice, array, shape
and callback payloads; `clone` deep-copies the active slice-bearing payload and
choices compare structurally like C11. `guard` emits the
same convention-named release calls as C11 with LIFO unwinding. `comptime`
`quote` / `unquote` / `splice` are expanded before either backend runs. Static
string literals coerce to `cstr` when passed to an extern flow, and `opaque`
handles lower to C pointers. The backend defines the `stdio`, environment,
file and TCP externs itself in IR, so those packages build without
`--c-source`; the C11 shims stay as their parity oracle. Callback values are
also supported: plain `callback` and `callback(T, ...) => R` lower to opaque C
function pointers. Signatures may use scalar parameters and results as well as
slices (`[T]`), including callbacks that take a slice and callbacks that return
a slice; `callback(flow)` passes the flow symbol directly on System V targets,
and on Windows x64 uses an internal C-ABI thunk when slices cross the callback
boundary. Extern flows with slice or callback parameters use the platform C ABI
(the `%LoiSlice` record is passed by reference on Windows x64). Callback values
can be stored in locals, shape fields, choice payloads and slices.
Async flows lower to internal spawn/entry helpers that use `pthread_create`
and `pthread_join`; `await` joins the task, loads its result and frees the task
and result buffers, matching C11. The LLVM path uses the MinGW pthread runtime
on Windows and rejects async on wasm32 targets because pthread is not available
there yet.

An explicit `--c-source FILE` is accepted for programs whose extern flows are
implemented in C; symbols already defined by the LLVM helpers are detected and
are not emitted twice. `--auto-c-source` is rejected. It emits opaque-pointer
IR with the same C symbols as the C11 backend and links it with `clang`; a
different compiler can be selected with `CC`.

Everything outside that subset is rejected with an `LLVM backend does not
support ...` diagnostic instead of being lowered incorrectly: indirect calls,
slices whose element is an opaque handle or recursive user type, shapes with
callbacks or opaque handles as slice elements, unresolved generic flow or shape
declarations, non-constant file-scope `Code` bindings and intrinsics without an
LLVM lowering.
`build --backend llvm` accepts multiple input files and `--obj-dir` for
multi-object builds; it still rejects `--emit obj|lib`, `--emit-c`, `--emit-h`,
`--emit-ir`, `--emit-llvm-ir`, `--arena-size`, `--source-map` and
`--auto-c-source` with exit 2. `examples/llvm_scalars.loi`,
`examples/llvm_slices.loi`, `examples/choices.loi`, `examples/ordering.loi` and
`examples/recent_features.loi` are complete programs that build with both
backends and print the same output.

---

## 15. Foreign C interop (`opaque`, `cstr`, `extern flow`)

Foreign declarations live in **vendored** files. Hand-written application code
imports them; it does not declare its own `extern` items unless it is writing a
binding.

### 15.1 Opaque handles

```loi
opaque SDL_Window
opaque SDL_Renderer
```

- An `opaque Name` is a foreign handle. The checker treats it as a distinct,
  copyable scalar; the backend represents it as `void *`.
- It cannot be dereferenced, indexed or inspected. It can only be stored,
  passed to flows and returned.
- `opaque` declarations may be `open` (exported) or `sealed` (default).

### 15.2 C strings

```loi
extern flow SDL_CreateWindow
    <- title: cstr
    <- x: i32
    <- y: i32
    <- w: i32
    <- h: i32
    <- flags: u32
    => SDL_Window
```

- `cstr` is an FFI-only, copyable handle to a NUL-terminated byte sequence.
- A string literal may initialize a `cstr` directly:

  ```loi
  title: cstr <- "Loi + SDL2"
  ```

- `cstr` values can be compared with `==`/`!=` and ordering operators using
  `strcmp`, and printed with `%s` or `{}`. They are not indexable or measurable
  directly; use `as [u8]` for byte access and `as cstr` to convert back. These
  casts call the runtime helpers and work for any expression, not only literals.

### 15.3 Extern flows

```loi
extern flow SDL_Init
    <- flags: u32
    => i32
```

- An `extern flow` has a signature but **no body**.
- The Loi name is the C symbol by default. To call a different C symbol
  (typically a generated shim), use `as`:

  ```loi
  extern flow sdl_create_window as loi_sdl_create_window
      <- title: cstr
      ...
      => SDL_Window
  ```

- Directions lower exactly like Loi flows: `<-` passes by value, `->`/`<->`
  pass an address.
- Supported parameter/result types: scalars, `bool`, `opaque` handles, `cstr`,
  `callback` as an input-only parameter, borrowed and mutable slices, and
  shapes whose fields are themselves FFI-safe. Variadic C functions and unions
  require a vendored C shim. Loi flows may declare one final `... xs: T`
  (section 6); `printf`, `format` and `fmt::` are the variadic intrinsics
  (section 14). Extern flows cannot be variadic.
- Extern flows are not checked for a body, ownership effects or allocation.
  Their contracts are the binding author's responsibility.

### 15.4 Building with C libraries

A package may ship a `bindings.json` next to its `.loi` module. The build
discovers that file from the modules it imported and applies the package's
include directories, defines, compiler flags, shims and link inputs
automatically:

```sh
# No --c-source or --cc-flag needed: vendor/sdl2/bindings.json supplies them.
loi build game.loi -o game

# raylib 5.5, same idea
loi build examples/raylib_window.loi -o janela
```

`bindings.json` paths are relative to the package directory. The linker fields
are applied after the generated objects, so a real static archive links with
the expected order:

```json
{
  "schema": 1,
  "package": "mylib",
  "include_dirs": ["include"],
  "defines": ["MYLIB_STATIC"],
  "shim": "mylib_shim.c",
  "link": {
    "kind": "static",
    "lib_dirs": ["lib"],
    "libs": ["mylib"],
    "archives": ["lib/libmylib.a"],
    "link_flags": ["-lm"]
  }
}
```

- `archives` lists explicit `.a` (or object) paths. They are passed to the
  linker verbatim, after the program objects. `libs` still passes `-l<name>`;
  with a `lib_dirs` entry that contains only `libname.a`, `-lname` also resolves
  to the static archive. Use `archives` when the file name does not follow the
  `lib<name>.a` convention or when the order matters.
- `targets` overrides the package defaults by host. Keys are matched first by
  OS (`linux`, `windows`, `macos`, ...) and then by the exact
  `<os>-<arch>` key (`linux-x86_64`, `windows-x86_64`, ...).
- The metadata hash is folded into the build configuration hash, so editing a
  `bindings.json` (or a referenced header/shim) invalidates cached objects and
  re-runs the linker. It is recorded in the build manifest.
- Command-line flags still win for overrides. The older explicit form remains
  valid:

  ```sh
  loi build game.loi -o game \
      --c-source vendor/sdl2/sdl2_shim.c \
      --cc-flag -Ivendor/sdl2/include \
      --cc-flag -lSDL2
  ```

- `--c-source FILE` compiles and links an extra C source (a vendored shim).
- `--auto-c-source` discovers shim files from imported packages and links only
  those that actually define a missing `extern flow` C symbol. The shim beside
  the declaring module wins; otherwise the nearest `stdlib/<package>_shim.c` is
  used. A candidate counts only when it contains a real C definition:
  `#define` lines, `#if 0` branches, comments and literals are ignored, while
  attributes between the parameter list and the body are accepted. Two
  different packages claiming one C symbol are reported as an ambiguity error
  naming both shims. Discovery is anchored at the importing file, never the
  process cwd, and explicit `--c-source` files keep their order and are linked
  once. The flag is opt-in and is rejected with `--emit obj` and `--backend llvm`.
- `--stdlib-dir DIR` adds a library root for logical imports (§13); repeatable, and
  shared by `check`, `gen`, `build`, `complete` and `semantic-info`. Use it to add
  a project or vendored library:
  `loi build main.loi -o main --stdlib-dir vendor/stdlib`.
  Project-local `stdlib/` directories are still checked first, and the compiler
  installation's own `stdlib/` remains the final fallback.
- `--obj-dir DIR` writes `<stem>.o` and `<stem>.h` into `DIR` (created if needed)
  instead of beside each source. It forces the multi-object pipeline even for a
  single input, so one source and many sources take the same path; an explicit
  `-o OUTPUT` is required. Object names are de-duplicated when two inputs share
  a stem. Without the flag, objects and headers stay beside their sources.
- `--cc-flag FLAG` forwards a flag to the C compiler and linker; use it for
  include paths and `-l` libraries. On link steps these flags follow the
  objects, so `-lSDL2` works in the expected order.
- `gen` still emits only the Loi translation unit. Extern symbols are resolved
  at link time.

### 15.5 Generating bindings from a C header

`tools/bindgen/bindgen.py` turns a C header into a vendored `.loi` file plus,
when needed, a C shim:

```sh
python3 tools/bindgen/bindgen.py \
    --header vendor/sdl2/include/SDL2/SDL.h \
    --include vendor/sdl2/include \
    --include vendor/sdl2/include/SDL2 \
    --output vendor/sdl2/sdl2.loi \
    --shim vendor/sdl2/sdl2_shim.c \
    --skipped vendor/sdl2/skipped.txt \
    --module sdl2 \
    --prefix SDL_
```

- Scalars and enums become `i32`/`u32`/... parameters and results.
- A `const T *` parameter becomes a borrowed `[T]` slice. The generated shim
  passes the slice's `data` pointer; any C length parameter stays explicit, so
  the call is `sample_checksum(bytes, bytes.len)`. `const char *` remains `cstr`.
- A mutable `char *` parameter becomes `<-> [u8]`, a writable byte slice. The
  compiler passes `<->` slices as a pointer to the slice struct, so the shim
  takes `LoiSlice *` and passes `buf->data`; the length parameter stays
  explicit. Writes go straight into the caller's storage.
- Complete, pointer-free C records become `shape`s; incomplete or unsafe
  records become `opaque` handles.
- Integer `#define` macros and enum constants become typed globals.
- Calls needing layout conversion are emitted as `extern flow ... as
  loi_bind_<module>_<name>` and implemented in the generated shim with
  `memcpy` plus `_Static_assert` size/alignment checks.
- Unsupported declarations are never guessed: variadics, unions,
  bitfields, inline arrays, pointer-to-pointer, wide strings, pointer results
  and pointers to unsafe records are skipped and listed in the skip report.

Generated bindings are conservative by design. Add a small hand-written shim
for the specific unsupported calls a program needs. `vendor/sdl2/` and
`vendor/raylib/` are complete worked examples, including their skip reports,
`bindings.json` metadata and build instructions.

The metadata next to the generated `.loi` is the single source of truth for
building and regenerating a package. It records the headers and generation
flags, the optional shim, and the link recipe (libraries, explicit archives,
defines and link flags). Consumers import the `.loi`; they do not repeat the
generation command or the FFI flags.

Regenerate from that metadata instead of repeating the long bindgen command
line:

```sh
loi bind generate raylib          # rewrite raylib.loi, its shim and skipped.txt
loi bind generate --check         # CI: fail if any tracked file is out of date
loi bind list                     # show discovered packages and link recipes
```

With no package name, `generate` uses every `bindings.json` under the current
directory. `--check` writes sibling temporary files and compares them byte for
byte, then removes them. Generation is reproducible: the command line and
absolute checkout paths are not embedded in the generated files.

### 15.6 C callbacks

`callback` is the fixed C ABI `int32_t (*)(int32_t, int32_t)`. Declare a C
function that takes one with `extern flow`, then pass a Loi flow through the
`callback(flow)` intrinsic:

```loi
extern flow reduce_range
    <- start: i32
    <- end: i32
    <- f: callback
    => i32

flow add
    <- acc: i32
    <- value: i32
    => i32
{
    => acc + value
}

flow main
    => i32
{
    sum <- reduce_range(1, 5, callback(add))
    print_int(sum)
    => 0
}
```

Other C function-pointer signatures are written with an explicit callback type.
`=> void` may be omitted when the callback returns nothing:

```loi
extern flow visit
    <- count: i32
    <- f: callback(i32) => void

extern flow sum_mapped
    <- count: i32
    <- f: callback(i32) => i32
    => i32

flow report
    <- value: i32
{
    print_int(value)
}

flow square
    <- value: i32
    => i32
{
    => value * value
}

flow main
    => i32
{
    visit(3, callback(report))
    => sum_mapped(3, callback(square))
}
```

- `callback(flow)` accepts exactly one non-`extern` Loi flow. Its parameters
  must all use `<-`; their types and result become the callback's signature.
  The flow's generated C symbol is passed directly; no thunk or userdata is
  emitted, and `callback` remains a closed intrinsic that cannot be redeclared.
- The inferred signature must match the callback type at the use site. The
  plain `callback` type is exactly `callback(i32, i32) => i32`. Parameters and
  the result may be slices (`callback([i32]) => i32`, `callback([i32]) => [i32]`),
  which use the `LoiSlice` C ABI layout in both backends.
- Callback values are copyable. They can be stored in locals, `shape` fields
  and slices, passed back to C, and called from Loi with `<-` arguments that
  match the declared signature (`f(x)`, `h.op(x)`, `ops[i](x)`). They cannot be
  compared, used in arithmetic or dereferenced from Loi.
- A `callback` parameter must use `<-`; C owns the call, so the value is
  input-only. An `extern flow` cannot return `callback`; ordinary Loi flows may
  return callback values.
- The generator still skips C function-pointer declarations; declare the
  `extern flow` by hand. The C backend emits one guarded typedef per signature.
  See `examples/callbacks.loi` and `examples/callback_signatures.loi` with their
  matching `_shim.c` files for complete buildable programs.

---

## 16. Formatting rules (`loi fmt`)

- 4-space indentation, no tabs.
- One statement per line.
- Shape, mark and choice bodies and flow signatures are vertical when they do
  not fit on one line; `loi fmt` chooses the canonical layout.
- Shape literals keep their single-line form when written that way.
- The formatter emits Flow Syntax only. Running `loi fmt` twice must be
  byte-identical (idempotent).
- `loi fmt` preserves `//` comments: standalone comments stay above the next
  declaration/statement, and trailing comments stay on their line. Comments
  inside multi-line expressions may move to the next statement boundary.
  Formatting is idempotent after that first normalization.
- `format_program` in the Rust API still drops comments; the CLI uses the
  comment-aware path.
- Do not hand-align fields with spaces; alignment is cosmetic and may change.

---

## 17. Never use (removed syntax)

The following forms are **not Loi** and must never appear in new code, tests,
examples, docs or generated bindings:

| Forbidden | Canonical |
|---|---|
| `fun f(...)` | `flow f ...` |
| `interface Name { ... }` | `shape Name { ... }` |
| `enum Name { ... }` | `mark Name { ... }` |
| `union Name { ... }` | `choice Name { Variant: T, ... }` |
| `let x = v` | `x <- v` |
| `var x = v` | `mut x <- v` |
| `in x: T` | `<- x: T` |
| `out x: T` | `-> x: T` |
| `inout x: T` | `<-> x: T` |
| `-> T` as a result | `=> T` |
| `return v` | `=> v` |
| `move(x)` | `give(x)` |
| `copy(x)` | `clone(x)` |
| `visible` / `hidden` | `open` / `sealed` |
| `[]T` | `[T]` |
| `T{ field: v }` | `T { field: v }` |
| `[]T{ a, b }` | `[T: a, b]` |
| `for in x in xs` | `for <- x in xs` |
| `for inout x in xs` | `for <-> x in xs` |
| `f(out x)` | `f(-> x)` |
| `alloc(out xs, ...)` | `alloc(-> xs, ...)` |
| `&&`, `\|\|`, `!` | `and`, `or`, `not` |
| `(T)x` | `x as T` |
| `&x` (address-of), `*p` (dereference) | `addr_of(x)`, `deref(p)` — raw `ptr<T>` operations, inside `unsafe`/`protect` |
| `nil` | `ptr_null<T>()` or `zeroed<ptr<T>>()` (nullable raw `ptr<T>`); `&` is bitwise AND only |
| `.lum` files | `.loi` files |

---

## 18. Complete canonical example

```loi
// Braces are scopes, brackets are data, arrows are movement.

shape Vec2 { x: f64, y: f64 }

shape Particle {
    pos:   Vec2
    vel:   Vec2
    mass:  f64
    alive: bool = true
}

open flow spawn
    <- at: Vec2
    -> p: Particle
{
    p.pos = clone(at)
    p.vel = Vec2 { x: 0, y: 0 }
    p.mass = 1
}

sealed flow clamp
    <- v: f64
    <- lo: f64
    <- hi: f64
    => f64
{
    if v < lo { => lo }
    if v > hi { => hi }
    => v
}

open flow main
    => i32
{
    mut mass: f64
    protect {
        mut p: Particle
        spawn(Vec2 { x: 10, y: 20 }, -> p)
        p.pos.x = clamp(p.pos.x + 5, 0, 100)
        mass = p.mass
    }
    if mass != 1 {
        => 1
    }
    => 0
}
```

Reference programs:

- `examples/flow_syntax.loi` — complete syntax tour.
- `examples/particles.loi` — same program, canonical output of `loi fmt`.
- `examples/tictactoe.loi` — deterministic self-play.
- `examples/language_basics.loi` — imports, globals, strings and slices.
- `examples/marks.loi` — finite tag sets, equality and state transitions.
- `examples/choices.loi` — tagged payloads, `is` tests and checked reads.
- `examples/views.loi` — zero-copy slice views and their lexical loans.
- `examples/options_results.loi` — official `Option<T>` and `Result<T, E>` in a settings parser.
- `examples/recent_features.loi` — brace declarations, comptime code, `Option<T>`, deep `clone`, `view`, structural comparison and `format` in one program.
- `examples/systems.loi` — bitwise flags, shifts and file/stdin I/O.
- `examples/ordering.loi` — structural equality and `Ord` sorting/search.
- `examples/std_collections.loi` — `Vec<T>`, `IntMap<V>`/`StrMap<V>`, `Option<T>`,
  `Result<T,E>`, bounds and `protect` in one program.
- `examples/std_color.loi` — ANSI color and style helpers from `std::color`
- `examples/std_text.loi` — UTF-8 bytes, JSON parsing/building and `format`
  without a C shim.
- `examples/std_io.loi` — guarded file handles, stdin lines, stdout and byte
  round-trips.
- `examples/meta_code.loi` — comptime templates with `quote`/`unquote` and two
  `splice` callers.
- `examples/contracts.loi` — `view`, `give`, `clone` and the rejected versions in
  `tests/errors/contracts_*.loi`.
- `examples/module_mangling.loi` — two modules exposing the same API names.
- `stdlib/std.loi` — standard library written in canonical Loi.

---

## 19. Project builds (`loi init` / `loi make`)

`loi init NAME` creates a deterministic project in the current directory. `NAME`
must start with an ASCII letter or `_` and contain only ASCII letters, digits,
`-` or `_`; an existing destination is never overwritten. The layout is:

```text
NAME/
  src/main.loi          # prints "hello, NAME"
  build.loi             # declares the project model and calls build::runner
  loi.zon               # package manifest (name, version, dependencies)
  loi.lock              # lockfile for reproducible builds
  .gitignore            # /output/ and /.loi/
  output/config.txt     # informational snapshot of the initial plan
  output/objects/.gitkeep
```

A fresh project is a normal package-manager project: the manifest and an empty
lockfile exist from the start, so `loi add` / `loi make` never have to invent
them or create a lockfile beside an unrelated source tree.

From the project root, `loi make` compiles and runs `build.loi`; it takes no
file argument. The generated script imports `build::runner` from the toolchain
library (`stdlib/build/runner.loi`), so build semantics stay in Loi and the Rust
driver only locates files, sets environment variables and relays the exit code. A
project `stdlib/` wins over the toolchain copy because logical imports prefer the
nearest library root (§13). `make` builds only; run `./output/NAME` separately.
`output/config.txt` is generated for humans and tools; the plan in `build.loi`
is authoritative and editing the snapshot does not change the build.

From the project root, `loi make` compiles and runs `build.loi`; it takes no
file argument. The generated script imports `build::runner` from the toolchain
library (`stdlib/build/runner.loi`), so build semantics stay in Loi and the Rust
driver only locates files, sets environment variables and relays the exit code. A
project `stdlib/` wins over the toolchain copy because logical imports prefer the
nearest library root (§13). `make` builds only; run `./output/NAME` separately.
`output/config.txt` is generated for humans and tools; the plan in `build.loi`
is authoritative and editing the snapshot does not change the build.

### 19.1 Declarative build model

A build declares a `model::Project`, hands it to `build::runner`, and lets the
model, graph, cache and executor decide what to build. The scaffolded plan is:

```loi
open import build::model
import build::runner

open flow main
    => i32
{
    protect {
        mut project: model::Project
        model::project("demo", -> project)
        mut app: u64
        model::executable(<-> project, "demo", -> app)
        model::add_source(<-> project, app, "src/main.loi")
        model::default_target(<-> project, "demo")
        => runner::make(<-> project)
    }
}
```

`runner::make` fills the context toolchain from `LOI_TOOLCHAIN_STDLIB` (or the
`LOI_TOOLCHAIN_LIB` alias), applies the configuration overrides below, validates
the project and executes the selected nodes in the deterministic order of
`build::order`. An empty `LOI_BUILD_TARGET` builds `default_target` (or every node
when no default is declared); a target id selects that target with its
dependencies and referenced tasks; `exe`, `obj` and `lib` select targets of that
kind or, when the project declares none of them, apply that kind to the default
target. Artifacts go to the paths declared on each target, defaulting to
`output/NAME`, `output/NAME.o` and `output/libNAME.a`, with objects under
`output/objects/` via `--obj-dir`. Each target and task has a content manifest
under `output/.loi-build/`; a fresh manifest plus an existing artifact prints
`[make] up to date`, and `LOI_BUILD_REBUILD=1` invalidates the selected
manifests first. Model projects import `build::exec`, so `loi make` links
`stdlib/ffi_wrap.c` and the shims discovered by `--auto-c-source`.

### 19.2 Legacy BuildPlan compatibility

`stdlib/build.loi` still exposes the original `BuildPlan`. Projects that import
it keep working: `loi make` compiles and runs `build.loi` unchanged, and the
plan's own fingerprint lives in `output/.loi-build-cache`. A plan is created
with `new` and passed through configuration flows before `run`:

```loi
import build as loi_build

open flow main
    => i32
{
    protect {
        mut plan: loi_build::BuildPlan
        loi_build::new("demo", -> plan)
        loi_build::source(<-> plan, "src/main.loi")
        loi_build::mode(<-> plan, "native")
        loi_build::optimize(<-> plan, "none")
        => loi_build::run(plan)
    }
}
```

Every configuration flow takes `<-> plan`; `new` and `run` are the only ones
that produce or consume the whole plan:

| Flow | Effect |
| --- | --- |
| `new(name, -> plan)` | Start a plan with safe defaults: exe, native, no optimization. |
| `source(path)` | Add a source file, resolved from the project root. Repeatable. |
| `lib(name)` | Add `-lNAME` to the linker flags. Repeatable. |
| `cc_flag(flag)` | Add a raw C compiler/linker flag. Repeatable. |
| `target(value)` | Select `exe`, `obj` or `lib`. |
| `profile(value)` | Select `debug` or `release` independently of optimization. |
| `mode(value)` | Apply a named preset: `native`, `release`, `size`, `test` or `web`. |
| `optimize(level)` | Select `none`, `debug`, `speed` (`-O2`) or `size` (`-Os`). |
| `run(plan)` | Compile every source and write the artifact under `output/`. |

`native` and `test` are debug builds with `-O0`; `release` is `-O2`; `size` and
`web` are `-Os`. `web` also adds `-sWASM=1`, `-sALLOW_MEMORY_GROWTH=1` and
`-sEXIT_RUNTIME=1`, so it requires `CC=emcc`. `optimize` also sets the matching
profile: `speed` and `size` use `release`, the others use `debug`. Invalid
names, modes, levels, library names and flags fail immediately with a message
that names the flow and the accepted values. The legacy runner needs
`stdlib/ffi_wrap.c` plus the shims discovered by `--auto-c-source`.

### 19.3 Direct BuildGraph API

Scripts can also use the model modules directly (`build::model`, `build::graph`,
`build::order`, `build::cache`, `build::exec`, `build::config` and
`build::validate`) and pass every `Project` explicitly through the canonical
`<-` / `->` / `<->` directions. No new keyword, global state or parallel
scheduling is added.

```loi
import build::model
import build::config
import build::exec

open flow main
    => i32
{
    protect {
        mut project: model::Project
        model::project("demo", -> project)
        config::apply_profile(<-> project, "release")
        mut game: u64
        model::executable(<-> project, "game", -> game)
        model::add_source(<-> project, game, "src/main.loi")
        => exec::run_project(project, "loi")
    }
}
```

The shapes are `Project`, `BuildTarget`, `BuildTask`, `Artifact`,
`BuildDependency`, `BuildConfig`, `BuildContext` and (from FASE 7)
`BuildToolchain`. Target constructors are `executable`, `static_library`,
`shared_library` and `object`; tasks cover `asset`, `embed_file`, `test`,
`install` and `clean`. `graph::build_graph` deduplicates edges by
`(from, to, kind)` and `order::order_project` performs a deterministic Kahn
sort that reports a cycle before execution. `cache::artifact_key(project, id,
program)` hashes declared content (including transitive dependency contents),
compiler path and configuration; manifests are committed atomically only after
success. `config::apply_profile` documents named profiles and precedence, and
`config::apply_env` applies and prints `LOI_BUILD_PROFILE`, `LOI_BUILD_OPTIMIZE`,
`LOI_BUILD_MODE`, `LOI_BUILD_C_COMPILER` and `LOI_BUILD_ARCHIVER`. A non-native
`target_os` / `target_arch` / `target_abi` requires an explicit toolchain; no
cross compiler, linker or flag is guessed. A script importing `build::exec`
must link `stdlib/ffi_wrap.c` and `stdlib/ffi_wrap.c` explicitly.

## 20. Package Manager (`loi add` / `fetch` / `tree` / `update` / `remove`)

The built-in package manager handles local, Git and URL dependencies. `loi.zon`
is the manifest (TOML format) and `loi.lock` is the lockfile.

### 20.1 Manifest (`loi.zon`)

```toml
name = "myapp"
version = "0.1.0"

[dependencies.mylib]
path = "../mylib"          # local path dependency

[dependencies.glib]
git = "https://github.com/user/glib"
branch = "main"            # git dependency

[dependencies.urlib]
url = "https://example.com/urlib.tar.gz"
integrity = "sha256-..."     # URL dependency with integrity
```

### 20.2 Lockfile (`loi.lock`)

Records exact versions and sources for reproducible builds. Written by
`loi fetch` and updated by `loi make` / `loi build` when package resolution runs.

### 20.3 CLI Commands

| Command | Description |
|---------|-------------|
| `loi init NAME` | Create project with `src/`, `build.loi`, `loi.zon`, `loi.lock`, `output/` |
| `loi add <name> --path PATH` | Add local path dependency |
| `loi add <name> --git URL --branch BRANCH` | Add git dependency |
| `loi add <name> --url URL --integrity HASH` | Add URL dependency |
| `loi fetch` | Resolve all dependencies, write `loi.lock` |
| `loi tree` | Print locked dependency graph |
| `loi update [PKG...]` | Refresh lockfile entries (all if no names) |
| `loi remove <name>` | Remove from manifest, lockfile, and cache |
| `loi clean --packages` | Remove `.loi/packages` cache |

### 20.4 Integration with `loi make`

`loi make` runs `build.loi` which spawns `loi build` for each target. Package
resolution runs in `augment_lib_dirs_with_packages` before loading modules:
package library roots (`<root>`, `<root>/src`, `<root>/lib`) are added to the
import search paths, and package build config (`include_dirs`, `libs`,
`cc_flags`, `link_flags`, `archives`) is merged into the target configuration.

### 20.5 Declarative API (`build::package`)

```loi
import build::model
import build::package

open flow main => i32 {
    protect {
        mut project: model::Project
        model::project("myapp", -> project)
        
        # Add local package root to import paths
        build::package::local(<-> project, "mylib", "../mylib")
        
        # Select fetched git package root (must be declared in loi.zon first)
        build::package::git(<-> project, "glib", "https://...", "main")
        
        # Copy package's build config onto a target
        build::package::link(<-> project, target_index, "mylib")
    }
}
```

`local` and `git` add packages to `project.packages` for use with `link`.
Manifest dependencies are resolved separately by the package manager and do not
appear in `project.packages` unless explicitly added via these APIs.
