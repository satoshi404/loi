# Standard-library language friction

This file records library designs that were tried and are blocked by the
current Loi language/checker. It is updated in the phase where the friction is
encountered. Each entry states what was attempted, the exact diagnostic, and
the language requirement needed to implement the design without a workaround.

## Phase 1 — `stdlib/vec.loi`

### Slice-containing element types cannot be moved or cloned through a vector

Attempted design: a generic `Vec<T>` whose `T` may itself be a slice, such as
`Vec<[u8]>`. The move-oriented push copied existing elements with
`grown[i] = give(v.data[i])` while growing and stored the argument with
`v.data[i] = give(value)`. The source was `/tmp/opencode/loi-phase0/vec_move_proto.loi`.

Resulting checker diagnostics included:

```text
error: cannot assign to immutable variable 'first'
error: use of moved value 'xs'
error: use of moved value 'xs'
```

The first diagnostic came from using `<-> first` for a value that the caller
had declared immutable. Making the callers mutable and retrying the inout path
still left the ownership problem: moving individual elements out of `v.data`
consumes the vector, so the vector cannot be used again.

The clone-based fallback prototype (`vec_proto2.loi`) uses
`grown[i] = clone(v.data[i])` and `v.data[v.len] = clone(value)`. It works for
scalars and composite shapes without slice fields, but the checker rejects
cloning a slice-containing composite:

```text
error: cannot copy [u64] implicitly; use give(...) or clone(...)
```

That diagnostic was observed while trying to return a shape containing a
slice from a `comptime flow` (`b_shape_slice.loi`), and the same limitation
applies to cloning such a value inside a generic vector operation.

Language requirement: support moving an element out of an inout composite
field without consuming the whole composite, or provide a clone operation for
composites that recursively clones slice fields. Until then `Vec<T>` is
documented as requiring cloneable `T`: scalars and shapes whose fields are
themselves cloneable without slices.

Resolved by Block A1 (giving a composite element now consumes only that element
path, with path-sensitive cross-flow summaries) and Block A2 (`clone` is now a
recursive deep copy: slice-containing `T`, including `Vec<[u8]>`, works). The
`clone`-inside-`protect` rule supplies the allocation region; the previously
blocked `vec_proto2.loi` pattern now type-checks and runs.

A follow-up attempt to replace `clone` with `give` in `vec_reserve`, `vec_pop`,
`vec_swap` and `slice_swap` exposed a second limitation: after a composite
element is moved, passing the whole vector to a `<-` flow such as `vec_len`
was rejected because a whole-place read overlapped every moved subpath.
**Resolved by Block A3:** the checker now summarizes the paths each `<-` flow
reads (forwarding them through calls) and accepts the whole-value argument when
those paths avoid the consumed ones. The `vec_len`-after-move pattern is
covered by checker and codegen tests.

### Borrowed slice views cannot escape a flow

Attempted design: `vec_as_slice<T>(<- v: Vec<T>) => [T]` returning `v.data`
directly. The source was `/tmp/opencode/loi-phase0/vec_as_slice_proto.loi`.

Exact diagnostic:

```text
error: cannot return a value borrowed from '<-' parameter 'v'; use clone(...)
  --> /tmp/opencode/loi-phase0/vec_as_slice_proto.loi:11:8
   |
11 |     => v.data
   |        ^^^^^^
```

Language requirement: slice borrow lifetimes (or a borrow-safe view type) so a
callee can return a slice that aliases storage owned by the caller for a
statically bounded region. The original library workaround was
`vec_as_slice<T>`, which allocated a new arena slice inside the caller's
`protect` and copied the live prefix into it.

**Resolved by Block A3 (real views):** the `view(xs, start, end)` intrinsic,
per-flow return-view summaries and lexical loans now allow a slice rooted in a
`<-` parameter to escape the call safely. Writes, moves and mutable borrows of
an overlapping source path are rejected while a view is live, and the source's
storage region still restricts where the result may be stored. New zero-copy
library flows are `slice_view<T>` and `vec_view<T>`; `vec_as_slice<T>` keeps
its detached-copy behaviour for callers that need an independent buffer.

### A generic slice literal cannot escape into an out-parameter

Attempted design: initialize an empty vector with `v.data = [T:]` inside
`vec_new<T>`. The source was `/tmp/opencode/loi-phase0/vec_proto.loi`.

Exact diagnostic:

```text
error: slice literal storage escapes the block that created it; keep it in a variable declared in the same block
  --> /tmp/opencode/loi-phase0/vec_proto.loi:10:14
   |
 7 | flow vec_new<T>
   | ---- allocated in this block
10 |     v.data = [T:]
   |              ^^^^ escapes here
```

Assigning a slice literal in the caller and passing it in was also tried; the
callee cannot write the slice header's `len`, and the C backend rejects that
assignment:

```text
error: lvalue required as left operand of assignment
```

Language requirement: either permit escaping slice literals into out-parameters
with an explicit lifetime/arena region, or make slice length writable so a
caller-owned buffer can be resized by the callee.

**Resolved by Block A4.** The empty literal `[T:]` emits `{ NULL, 0 }` and needs
no backing array, so the checker no longer taints it with the current lexical
block; it can be returned or assigned into an out-parameter. Non-empty literals
still carry block storage and remain confined to their block. Separately, slice
member places now use the real `LoiSlice` field name (`len`) in generated C, so
`s.len = n` through a `<->` parameter compiles and runs. `vec_new<T>` now uses
`v.data = [T:]`, `v.len = 0`, `v.cap = 0` and no longer needs a `protect`;
`vec_push<T>` reserves at least one slot on first growth. The remaining
constraint is unchanged: growing a vector still calls `alloc` and therefore
needs a caller `protect` region.

### Generic comparisons fail for composite `T` — resolved

Attempted design: generic ordering helpers (`math_min<T>`, `math_max<T>`) over
arbitrary `T`. The Phase 0 probe `d_generic_cmp.loi` confirmed:

```text
error: operator requires numeric operands, found Bad and Bad
```

Block A5 first added `T: Clone + Copy + Eq` bounds so `vec_find<T>` and
`slice_find<T>` could search numbers, bool, marks and `[u8]`. `Copy` marks flows
that pass `T` by value; `Clone` documents flows that copy elements.

**Resolved by structural `Eq` + `Ord`.** `==`/`!=` now compare numbers, bool,
marks, `cstr`, opaque handles, shapes, choices and slices structurally; the
new `Ord` bound covers `<`, `<=`, `>` and `>=` with a lexicographic rule, except
for opaque handles and callbacks, which have no order. `vec_find<T>` now works
on whole-shape needles and `vec_sort<T>`/`vec_binary_search<T>` declare
`T: Clone + Ord`; `examples/ordering.loi` sorts and searches `Vec<Task>` by
priority, status, id and label. Checker, monomorphizer and C backend share the
rule via `types::ComparisonCaps`/`ComparisonEnv`.

Still open: compile-time **ordering** of non-numeric values. `const_eval`'s
`compare_values` is numeric-only for `<`, `<=`, `>` and `>=`, so ordering a
shape, mark or slice in a `comptime` expression or global initializer reports
`comparison requires numeric compile-time values`; runtime comparisons are
unaffected. Compile-time `==`/`!=` are structural for slices, shapes, marks and
choices (Frente 5, 2026-12-01). `math_min<T>`/`math_max<T>`/`math_sum<T>` still
require numeric `T` because they perform arithmetic, not because ordering is
unavailable.

### Generic sum types cannot be `choice` declarations

Attempted design: a generic `choice Option<T> [ Some: T, None ]` or
`choice Result<T, E> [ Ok: T, Err: E ]` as the official optional/error types.
The checker rejects generic choices twice: the parser has no type parameters on
`choice` declarations, and `valid_choice_payload` in `src/checker.rs` permits
only scalars, marks and slice-free shapes as payloads. A payload such as `T` or
`[u8]` is neither.

Exact diagnostic for a slice payload:

```text
error: choice 'Option' variant 'Some' cannot hold [u8]; payloads must be scalars, marks or slice-free shapes
```

**Resolved by Block A6 with a documented shape-based representation.**
`stdlib/option.loi` and `stdlib/result.loi` use generic shapes with a `bool` tag and
typed payload fields, following the same `found`-plus-default pattern as
`map_*_lookup`. The unselected field is zero-initialized and is only read by
the library's guarded flows. This keeps the ABI and the closed `choice` rules
unchanged and lets `T` contain slices, at the cost of no exhaustive pattern
match: callers test the tag explicitly. A future generic-choice design would
need parser, monomorphizer and C-union changes and is not planned here.

## Phase 2 — `stdlib/string.loi` and `stdlib/hash.loi`

### Character literals do not exist

Attempted design: write byte-oriented tests with character literals, for
example `str_contains("banana", 'n')` and `c: u8 <- 'n'`. The probe was
`/tmp/opencode/loi-phase0/char_literal.loi`.

Exact diagnostic:

```text
error: unexpected character '''
 --> /tmp/opencode/loi-phase0/char_literal.loi:4:14
  |
4 |     c: u8 <- 'n'
  |              ^

1 error
```

Language requirement: a `u8` character-literal form with escapes. Current
workaround: pass the numeric byte value (`110` for `n`) to `str_count`, or pass
a one-byte string slice (`"n"`) to `str_index_of` and `str_contains`. The
library APIs themselves are not blocked; only the test spelling changed.

### No allocation-free dynamic error formatting was needed

No Phase 2 flow was blocked. `str_repeat` checks multiplication overflow before
allocating and calls `panic` with a literal, flow-naming message; `hash_*` flows
are pure. The `if false { panic(name) }` placeholder initially written into
`stdlib/string.loi` was dead code and was removed after the tests passed.

## Phase 3 — `stdlib/crc32.loi`

### Comptime flows cannot assign to shape fields

Attempted design: build a packed shape of compile-time table words by mutating
its fields in a `comptime flow`. The probe was
`/tmp/opencode/loi-phase0/comptime_shape.loi`. An uninitialized local shape
failed first:

```text
error: initializer for global 'PACK' must be a compile-time constant: comptime flow bindings require an initializer
  --> /tmp/opencode/loi-phase0/comptime_shape.loi:22:15
```

Giving the local a shape literal and assigning fields then produced:

```text
error: initializer for global 'PACK' must be a compile-time constant: comptime flows can only assign to local bindings
  --> /tmp/opencode/loi-phase0/comptime_shape.loi:22:15
```

Language requirement: permit field assignment on local composite bindings
inside a `comptime flow`, or provide a compile-time builder form. Current
workaround: compute each packed word in a scalar `comptime flow` and construct
the table in a global slice literal whose elements are `comptime` calls; the
C backend emits it as a static named array.

### A 256-entry table cannot be packed into `u64` words

Attempted design: pack eight 32-bit entries into each `u64` with shifts up to
224 bits. The probe was `/tmp/opencode/loi-phase0/comptime_pack_shape.loi`.

Exact diagnostic:

```text
error: initializer for global 'PACK' must be a compile-time constant: shift count is out of range
  --> /tmp/opencode/loi-phase0/comptime_pack_shape.loi:45:15
```

Language requirement: a wider integer type or compile-time byte arrays so 256
32-bit entries can be stored compactly. Current workaround: use the 16-entry
reflected nibble table, pack two 32-bit entries per `u64`, and process two
nibbles per input byte. It is still generated entirely by `comptime` flows and
matches a bitwise reference on known vectors and seeded data.

## Phase 4 — `stdlib/map.loi`

### Slice keys are stored in a contiguous buffer

Attempted design: `StrMap<V>` with a `keys: [[u8]]` field so each entry owns its
key slice directly. This was the same slice-containing-composite limitation
recorded in Phase 1: slices could not be cloned recursively and moving one out
of an inout composite consumed the map. No new diagnostic was needed for this
phase; the Phase 1 record applied unchanged.

Block A1 (path-sensitive partial moves) and Block A2 (recursive deep `clone`)
lift the language restriction, so a `[[u8]]` value is now representable. The
current contiguous-buffer design is retained deliberately: storing all key
bytes in one `keys: [u8]` arena buffer with `starts` / `lengths` arrays avoids a
per-key allocation and keeps rehashing cheap. It is no longer a workaround for
a checker limitation.

No other Phase 4 design was blocked. `IntMap<V>` and `StrMap<V>` are generic
only over `V`, which must be cloneable (recursive deep clone now covers values
that contain slices).

## Phase 5 — `stdlib/random.loi`

No Phase 5 design was blocked. `Rng` is a single `u64` inout state; xorshift64*,
bounded draws, picking and Fisher–Yates shuffling all fit in pure Loi without
allocation. The only earlier test mistakes were ordinary language rules: a
binding passed with `<->` must be declared `mut`, and two inout calls cannot be
sequenced inside one expression. Neither is a blocked design.

## Block B1 — real modules and namespaces

### Public library items had to become `open`

Once `open`/`sealed` was enforced across module boundaries, calls to default-
sealed public stdlib flows were rejected:

```text
error: 'ctype_is_digit' is sealed in module 'ctype' and cannot be used from module 'main'
```

Public flows, shapes, globals, marks and choices in `ctype`, `math`, `net`, `os`
and `random` were changed to `open`, and `tools/bindgen/bindgen.py` now emits
`open` on every generated declaration. Internal helpers stay `sealed`, and a
module still accesses its own sealed items.

### Declaration names remain global per compilation unit — resolved

Module qualification initially disambiguated references, not declarations or C
symbols. Two imported modules that both declared `helper` failed in the checker
even when every call was qualified:

```text
error: duplicate function 'helper'
```

Probe: `/tmp/opencode/loi-b1-friction`. **Resolved by module-qualified
mangling:** names declared in more than one module receive an internal
`<module>::<name>` spelling and distinct C symbols. Unqualified names bind to
the current module first; a call from a third module is an explicit ambiguity
error listing the qualified candidates. Unique names keep their old symbols, so
single-module programs and the standard library remain ABI-compatible. Two
resolved names that sanitize to the same C identifier are rejected rather than
silently producing a duplicate definition.

## Block B2 — linear resources and `guard`

### The release name is the full snake-case shape name

The first realistic example declared `shape Connection` with a release flow
named `conn_release`. The checker rejected it:

```text
error: shape 'Connection' has no resource release flow 'connection_release'
```

`guard` derives the flow name from the entire shape name, not from the binding
name or an abbreviation. `Connection` needs `connection_release`; `HttpClient`
needs `http_client_release`. There is no alias or attribute to override it, so
two shapes with the same snake-case name cannot both be resources in one
compilation unit. The example was renamed to `connection_release` and now
checks, builds and runs.

### The release signature is exact

A release flow with `<-` instead of `<->`, an extra parameter, or a result is
rejected at the `guard`:

```text
error: invalid resource release flow 'file_release' for shape 'File'; expected flow file_release(<-> value: File) with no return
```

This is deliberate: the compiler synthesizes the call, so the direction,
parameter count and void result must be unambiguous. A hand-written release
that also returns a status code has to put that status in a mutable global or
field instead.

### No standard-library resource API yet (resolved by B3)

`guard` worked with any shape that had a matching release flow, but Loi had no
long-lived file or socket handle library. A real program had to declare its own
shape and release flow first; `examples/guard_resources.loi` still shows that
pattern. Block B3 added OS-backed `File` and `TcpStream` handles to
`stdlib/os.loi` and `stdlib/net.loi`.

## Block B3 — standard-library linear handles

### A cross-module release flow must be `open`

The module resolver already enforced `open`/`sealed` for names written in source,
but the release call inserted by `guard` had no source-level name to check. A
probe with a sealed `handle_release` in another module was accepted by `check`
and would fail at link time. The resolver now derives the release name from the
guard's declared type or initializer result and runs it through the same
visibility check. The exact diagnostic is:

```text
error: 'handle_release' is sealed in module 'resource' and cannot be used from module 'main'
 --> /tmp/opencode/loi-friction-b3/main.loi:5:21
  |
5 |     guard handle <- make_handle() {
  |                     ^^^^^^^^^^^^^ sealed item used here

1 error
```

The stdlib release flows `file_release` and `tcp_stream_release` are therefore
`open`. Probe: `/tmp/opencode/loi-friction-b3`.

### Read buffers must be caller-owned

`file_read` and `tcp_stream_recv` take the destination with `<->`. Passing a
non-empty slice literal or a buffer that escapes its `protect` region is
rejected by the existing ownership and region rules. Callers allocate the
buffer in an enclosing `protect` block and pass it with `<->`; the release flow
then runs before that region is restored.

## Block B4 — binding generator input buffers

### `const T *` parameters were reported as skipped

Real headers pass read-only buffers as `const unsigned char *` or `const int *`
plus a separate length. The generator reported them as unusable:

```text
error-equivalent skip: sample_checksum: parameter 'bytes' is a const pointer to a scalar
```

Those functions appeared in `vendor/sdl2/skipped.txt` and
`vendor/raylib/skipped.txt` even though the C call is safe: the callee only
reads the buffer for the duration of the call. **Resolved by Block B4:** the
parameter now binds as a borrowed `[T]` slice and the generated shim passes
`slice.data`. The C length parameter stays explicit rather than being guessed
from a neighbouring argument name, so the caller writes
`sample_checksum(bytes, bytes.len)`. `const char *` remains `cstr`, and const
pointer results remain skipped because no Loi type expresses who owns the
returned storage.

## Block B5 — binding generator writable buffers

### Mutable `char *` parameters were reported as skipped

Functions that fill a caller-owned buffer, such as
`int sample_fill(char *buf, int len)`, were skipped:

```text
error-equivalent skip: sample_fill: parameter 'buf' is a mutable char buffer; use a vendored shim
```

The C call is safe as long as the caller owns the storage and passes its real
length, which is exactly what a mutable Loi slice expresses. **Resolved by
Block B5:** the parameter binds as `<-> [u8]` and the caller writes
`sample_fill(<-> buffer, count)`. The generated shim receives `LoiSlice *`
because the C backend passes `<->` slices by pointer, then forwards
`buf->data`. The length parameter stays explicit, and mutable pointer results
remain skipped because ownership of the returned storage is unspecified.

## Block B6 — C callbacks

### Flows could not be passed across the FFI boundary

C APIs such as reducers, sorters and event dispatchers take function pointers,
but Loi flows were not values and the bindgen skip report said:

```text
error-equivalent skip: sample_for_each: parameter 'cmp' is a function pointer
```

Binding these calls by hand still required a global C thunk per callback, with
a bespoke signature and a way for the thunk to reach the Loi flow. **Resolved
by Block B6:** Loi has a fixed-ABI `callback` type
(`int32_t (*)(int32_t, int32_t)`) and a `callback(flow)` intrinsic. The checker
accepts only a non-extern flow with exactly `<- a: i32, <- b: i32 => i32`, and
the generated C passes that flow's symbol directly: no thunk, trampoline or
userdata is needed. Callback values are copyable and storable, but Loi cannot
call, compare or dereference them, so the narrow ABI stays honest.

The generator still skips C function pointers: automatically choosing a thunk
would have to guess closure state and lifetime, which Loi does not express.
Declare those `extern flow`s by hand; `examples/callbacks.loi` and
`examples/callbacks_shim.c` show the complete pattern.

### The fixed callback ABI excluded common C callbacks

Attempted design: bind a C visitor that takes a value callback such as
`int32_t (*)(int32_t)` and a notifier such as `void (*)(int32_t)`. Writing the
`extern flow` parameter as plain `callback` made the checker reject the Loi
flow with:

```text
error: argument 'f' has type callback(i32) => i32, expected callback
```

Language requirement: let a callback type carry the C signature while keeping
flows non-first-class and thunk-free. **Resolved:** callback types may now be
written as `callback(T, ...) => R`, with `void` as a result; `callback(flow)`
infers the signature from a non-extern, all-`<-` flow and the use site checks
that it matches. The backend emits one guarded typedef per signature and still
passes the flow symbol directly. `examples/callback_signatures.loi` and
`examples/callback_signatures_shim.c` show the complete pattern.

## Block L1 — deterministic stdio byte I/O

### `read_stdin()` waits for EOF

The first LSP transport probe used `read_stdin()` for a `Content-Length` body.
It blocked until the client closed stdin, so a request/response loop could never
make progress with a live connection. `read_line()` reads headers incrementally,
but there was no way to request exactly N body bytes. **Resolved by Block L1:**
`stdlib/stdio.loi` exposes `stdio_read_exact(<-> data) => i64`, backed by repeated
`fread` in `stdlib/stdio_shim.c`. It returns when the buffer is full, at EOF, or on
error; a short non-negative count is an EOF signal the caller must handle.

### stdout needed an explicit flush

`printf` and `print` write through C stdio. When stdout is a pipe, output stays
buffered, so a server can wait for the next request while its response is still
in userspace. **Resolved by Block L1:** `stdio_write_all(<- data) => i64` writes
all bytes and `stdio_flush()` calls `fflush(stdout)` before the next read. The
frame-echo test keeps stdin open and uses a 10-second timeout to prove the loop
does not depend on EOF.

### Mixing raw descriptors with stdio would reorder output

`stdlib/os.loi` and `stdlib/net.loi` use file descriptors and `read`/`write`, while the
print intrinsics and the new stdio flows use `FILE*`. Buffering makes their order
unpredictable on the same stream. The contract is therefore explicit: use the
stdio flows for stdin/stdout, keep raw descriptors for files and sockets, and
never mix the two APIs on one stream. `examples/stdio_frames.loi` shows the
complete framing pattern; a zero-length frame is its shutdown sentinel.

## Block L2 — JSON in pure Loi

### A mark cannot be passed as a flow argument across modules

Attempted design: store `JsonKind` directly in `JsonNode.kind` and pass it to
helpers such as `json_node(kind: JsonKind, ...)`. A minimal probe with the mark
declared in the same file still failed at the call site:

```text
error: unknown variable 'JsonKind'
```

Marks work in local bindings and comparisons, but not as call arguments here.
Language requirement: treat mark constructors as first-class values usable in
argument position. Workaround for L2: nodes store internal `u8` kind codes
(0 null, 1 bool, 2 number, 3 string, 4 array, 5 object) and the public
`json_kind` flow maps them back to the `JsonKind` mark. The mark stays in the
public surface documented in `SINTAXE.md`.

### Contiguous node indices cannot represent nested containers

Attempted design: give each array/object a `child_start` into the shared node
table and compute children as `child_start + i`. That works for flat documents,
but nested containers append their own nodes between the parent's children, so
round-tripping `{"b":[1,2,{"x":null}]}` emitted stray `null` and empty-key
members. The exact mismatch was:

```text
left:  {"b":[1,2,{"x":null},null],"":1,"":2,"":{"x":null},"x":null,"a":"x/y"}
right: {"b":[1,2,{"x":null}],"a":"x/y"}
```

Language requirement: none — this is a data-structure design bug, not a
language limit. `JsonDoc` now owns a separate `children: Vec<i64>` arena: each
container records a window into that arena, and only the handles of its direct
children are appended there. Nested nodes can be interleaved freely in the node
table.

### Uninitialized aggregate locals are not safe defaults

Attempted design: declare `mut parser: JsonParser` and `mut out: Vec<u8>`
without calling a constructor, then push into their vectors. Checking passed,
but the program trapped at runtime:

```text
loi: slice index out of bounds at 235:5
```

The generated slice had length zero and no backing storage because the vector
fields were never initialized. Workaround for L2: call `vec_new<JsonNode>`,
`vec_new<u8>` and `vec_new<i64>` on parser state, and `vec_new<u8>` on the
serializer output, before the first push. This matches the existing
`Vec<T>` contract that `vec_new<T>` needs no `protect` but growing flows do.

## Block L3 — JSON-RPC over stdio

### Responses cannot be built with the JSON parser

Attempted design: build a response `JsonDoc` and call `json_stringify` on it,
just as the request side uses `json_parse` and `json_object_get`. The library
only parses existing text: it has no constructor flow for a node, no way to set
a scalar on a fresh node, and `json_stringify` always emits the document rooted
at the parsed node table. There is no language diagnostic — the API simply has
no verb for "make a number node" or "attach a string key". Library requirement:
a JSON *builder* (`json_new`, `json_set_*`, `json_push_*`) that allocates in
`protect` and shares the node/child-arena representation with the parser.
Workaround for L3: `jsonrpc_send_result` and `jsonrpc_send_error` append raw
bytes to a `Vec<u8>`. The `result` argument is documented as a raw JSON literal
and `message` must not need escaping, which keeps the narrow contract honest.

### There is no integer-to-bytes conversion in the library

Attempted design: use the `print_int` intrinsic to write the response `id`
into the output buffer. `print_int` only writes to stdout, which would put the
number *before* the rest of the frame, and it returns no bytes. No conversion
such as `i64_to_string` exists in `stdlib/std.loi` or `stdlib/string.loi` (verified by
searching every `stdlib/*.loi`). Library requirement: an allocating
`i64_to_bytes` / `u64_to_bytes` helper in `stdlib/std.loi` or `stdlib/string.loi`.
Workaround for L3: a private `jsonrpc_append_i64` flow handles the sign and
builds decimal digits with `% 10` / `/ 10`, pushes them in reverse into a small
`Vec<u8>`, then emits them in order. It also avoids `-(value + 1)` overflow for
the minimum `i64` by widening through `u64` before negating.

## Block L4 — LSP diagnostics

### A Loi server cannot compile the document it has just opened

Attempted design: handle `textDocument/didOpen` by running
`loi check <uri> --error-format json` from the server and publishing the
result. There is no spawn, exec, `system` or `popen` intrinsic — the closed list
in `src/checker.rs` and every `stdlib/*_shim.c` were searched — and `stdlib/os.loi`
only exposes pid/time/sleep/environment/errno/exit. Language/library
requirement: a process API with captured stdout/stderr and an exit status.
Workaround for L4: the client (or test harness) writes the compiler's JSON to a
file and names it in `params.diagnosticsPath`; the server uses the existing
`read_file` intrinsic. This keeps the diagnostics genuinely compiler-produced,
but it is a bridge, not in-process analysis. **Resolved in Block L5**:
`stdlib/process.loi` and `stdlib/process_shim.c` now provide spawn with captured
output, the server runs `loi check` itself, and `diagnosticsPath` is gone.

### A clean check emits no JSON at all

Attempted design: treat the compiler output as an array and call
`json_array_len` directly. `loi check CLEAN --error-format json` writes zero
bytes to stderr and exits 0, while a failing check writes an array; there is no
`[]` sentinel and no documented JSON envelope with a status field. Loi's
`json_parse` rejects empty input, so a naive implementation would silently
skip publishing anything and leave stale markers in the editor. Library/CLI
requirement: always emit a well-formed JSON document (even `[]`) when
`--error-format json` is requested. Workaround for L4:
`lsp_publish_diagnostics` treats an empty or malformed snapshot as an empty
array and still sends the notification, which clears previous markers.

### Escaping a string that was never parsed needs a hand-written encoder

Attempted design: build the notification with `json_stringify`, as the request
side uses `json_parse`. The JSON library can only serialize a node table that
came from parsing text; it has no constructor for a new string node, so a URI
or a message taken from a compiler diagnostic cannot be fed back through it.
This is the same builder gap recorded in Block L3, now visible on the output
side. Library requirement: an allocating `json_build_string` / `json_quote`
flow. Workaround for L4: a private `lsp_json_escape` appends the escapes for
`"`, `\`, newline, carriage return, tab and control bytes (`\u00XX`) directly
into a `Vec<u8>`.

## Block L5 — Process spawning

### Extern flows cannot own heap memory or return foreign pointers

Attempted design: have the C shim return a `char*` capturing stdout and bind it
as an extern flow returning `cstr` or `[u8]`. `extern flow` declarations are not
checked for allocation regions (`LOI_SPEC.md` §4.9): the contract is the binding
author's responsibility, and a raw C pointer would escape Loi's `protect`
lifetime with no release flow. Language/library requirement: a linear resource
plus a convention-named release flow, as `File` and `TcpStream` already use.
Workaround for L5: the shim keeps captured buffers in a fixed C-side table and
returns only a positive integer handle. `stdlib/process.loi` wraps it in a
`Process` shape with `process_release`, so `guard` frees the buffers on every
exit path. Output is copied into caller-owned `[u8]` buffers allocated inside
`protect`, exactly as `file_read` and `stdio_read_exact` do.

### There is no slice-of-slices FFI type for `argv`

Attempted design: pass `args: [[u8]]` straight to an extern flow expecting an
`argv` array. Nested slices lower to `LoiSlice` in C, not `LoiSlice*`, and the
shim ABI would need to copy each byte string into a NUL-terminated `char*`
anyway. Library requirement: an FFI-safe string-array type with a documented
NUL/length convention. Workaround for L5: `/bin/sh -c` takes a single byte
string, and `process_spawn_args` builds it in pure Loi, single-quoting the
program and every argument (including the `'\''` escape for an embedded quote).
This keeps untrusted arguments from changing the command, at the cost of one
shell process per spawn; a direct `execvp` path would need the new FFI type.

### Pipes deadlock on large child output

Attempted design: capture stdout and stderr with two `pipe()` calls and read
them in the parent after `waitpid`. A child writing more than the pipe buffer
to stderr blocks forever while the parent is blocked in `waitpid`. Library
requirement: a non-blocking/polling capture helper, or a documented rule to
drain before waiting. Workaround for L5: redirect both child descriptors to
`tmpfile()` streams with `dup2` before `exec`, then `waitpid` and `fread` the
rewound temporary files. A 200 KB capture test verifies the no-deadlock path.

### An unset environment variable has no string accessor

Attempted design: use the existing `os_env_i32` to locate the compiler named by
`LOI_COMPILER`. It parses only integers and falls back on malformed input, so a
path cannot be read. Workaround for L5: add `loi_os_getenv` to `stdlib/os_shim.c` —
it copies the value into a caller-owned byte buffer and returns its full length
(or -1 when unset) — and expose `os_env(name: [u8]) => [u8]` in `stdlib/os.loi`,
which allocates the result in the caller's `protect` region.

## Block L6 — JSON builder and integer conversion

### Responses are assembled by concatenating raw JSON fragments

Attempted design: keep extending `jsonrpc_send_result` and
`lsp_publish_diagnostics` with string fragments such as
`",\"message\":\""`. The existing parser has a full node/arena model, but no
way to create a node from a Loi value, so protocol code duplicated escaping,
comma placement and key order in two modules. Language/library requirement: a
builder over the same `JsonDoc`, so parsed and generated documents share one
serializer. Workaround for L6: `json_new` plus `json_new_*` constructors and
`json_array_push` / `json_object_set` / `json_set_root` build a node table in
pure Loi. `jsonrpc_send_result` still takes a raw JSON literal for its
`result`, but the LSP notification is now built from values, and
`lsp_json_escape`, `lsp_append_u64` and `jsonrpc_append_i64` are gone.

### Numbers have no decimal representation in Loi

Attempted design: reuse the digit loops from `jsonrpc_append_i64` and
`lsp_append_u64` in each new call site, appending bytes to a `Vec<u8>`. That
works only for code that already has a byte buffer and cannot produce a `[u8]`
value for a number. Language/library requirement: a standard conversion from
integers to byte strings, including the full `u64` range and `i64::MIN`.
Workaround for L6: `i64_to_bytes` and `u64_to_bytes` in `stdlib/std.loi` count the
digits, allocate exactly that many bytes in `protect`, and fill them from the
least significant digit; `i64::MIN` uses `(-(value + 1)) as u64 + 1` so no
signed overflow occurs. `json_new_i64` / `json_new_u64` use them directly.

### A raw number node cannot point into the input text

Attempted design: give a builder-created number node `kind = 2` with offsets
into `doc.strings` and let `json_stringify` read `doc.text` as usual. That
would read uninitialized bytes because a builder document has no input text.
Language/library requirement: either a separate number arena in `JsonDoc` or an
explicit marker for the backing arena. Workaround for L6: add
`JsonNode.from_strings: bool` and a `json_number_bytes` accessor; parsed
numbers keep pointing into `doc.text`, while built numbers point into
`doc.strings`. No existing accessor signature changed.

### Arbitrary byte strings were not always serialized as valid JSON

Attempted design: escape only `"` and `\` in object keys, and leave control
bytes other than `\b`, `\f`, `\n`, `\r` and `\t` unescaped in strings. A built
string containing byte `0x01` produced invalid JSON, so a builder could not
promise round-tripping arbitrary `[u8]` values. Workaround for L6: one shared
`json_write_escaped` helper escapes every byte below `0x20`, using `\u00XX`
for the ones without a short escape, and is used for both strings and keys.

### Large negative literals are narrowed before conversion

Attempted design: test `i64_to_bytes(-9223372036854775808)` by writing that
literal directly. The generated C called `loi_neg_i32` with the 64-bit literal
and truncated it, so the value reached the flow as `0` or `-1`. This is a
checker/codegen literal-typing limitation, not a conversion bug; it is recorded
as an Open Design Question in `PROGRESS.md`. Workaround for L6: derive
`i64::MIN` as `9223372036854775808 as i64` from a `u64` literal in the test.
The conversion itself handles the full range.

## Opt-in LLVM backend

### The draft IR was not compilable LLVM IR

`src/ir.rs` emits a textual draft with pseudo-instructions such as `ptr<T>`,
`slice<T>`, `type{bits}`, `jump`, `condjump`, `imm`, `allocslice`, `indexslice`
and `bitnot`. Feeding its output to `clang -x ir` fails at the first type, and
`--emit-ir` has always been a debugging view rather than a second production
backend. Turning it into real LLVM IR would have meant rewriting working draft
code used by existing tooling. **Resolved:** a separate `src/llvm.rs` lowers the
checked, monomorphized AST directly to textual IR with opaque pointers and the
same C symbols; the C11 backend and `--emit-ir` are untouched.

### Ownership features need an agreed LLVM ABI

A first attempt to route the whole language through the new emitter reached
`protect`, borrowed slice views, callbacks and `comptime` values without an
agreed LLVM representation. **Resolved for regions and scalar slices:** the
LLVM backend now uses `%LoiSlice = type { ptr, i64 }` to match C's `LoiSlice`
ABI, supplies its own bump-arena and checked-index helpers, and lowers
`protect` by saving and restoring the arena top. `examples/llvm_slices.loi`
builds with both backends and prints identical output, including the runtime
diagnostic for an out-of-bounds index. **Resolved for scalar callbacks:** plain
`callback` and `callback(T, ...) => R` lower to opaque C function pointers when
their components are LLVM scalars, and `callback(flow)` passes the flow symbol
directly; callback slices and non-scalar or nested signatures remain rejected.
Shapes with scalar fields now lower to structs, and `->` / `<->` parameters use
the C11 pointer ABI, so whole-value replacement and field writes are observable
in both backends. The LLVM backend also defines the `stdio`, environment, file
and TCP externs, so those packages need no C shim. `comptime`, marks, choices,
opaque handles, globals, generic declarations, inherited `cstr` values and
composites with slice elements still have no agreed ABI and remain rejected with
an `LLVM backend does not support ...` diagnostic. `process`, `lsp`,
`encoding/jsonrpc` and `build/cache` therefore still use their C shims on the
C11 path. LLVM is the preferred path; C11 remains the default backend,
compatibility path and semantic oracle.

## Block L7 — playground and LSP integration

### A document path received from JSON is not a `cstr`

Attempted design: `didOpen` / `didChange` extract the document URI, strip
`file://`, and pass the resulting `[u8]` directly to
`file_open_write(path)` in `stdlib/os.loi`. A temporary probe with a `path: [u8]`
parameter failed at check time with:

```text
probe.loi:6:34: argument 'path' has type [u8], expected cstr
```

`cstr` is an FFI-only, NUL-terminated type that a string literal may initialize,
but Loi has no checked way to promise that a runtime slice is terminated. A
pure-Loi conversion would need either a language rule for `slice as cstr` with
proof of termination or an owned C-string type. Workaround for L7: add
`stdlib/lsp_shim.c` with `loi_lsp_write_document(path, text)`, whose C implementation
copies both slices into NUL-terminated buffers; `stdlib/lsp.loi` exposes the narrow
`lsp_write_document` flow. The shim is linked only into the trusted server-side
LSP build, not into browser-submitted playground programs.

A first version wrote the editor buffer straight to the URI's path. That is
safe for the playground's temporary document but destructive for a real editor:
every `didChange` would overwrite the user's file. Resolved in the L7 follow-up:
`stdlib/lsp.loi` also exposes `lsp_remove_document`, backed by
`loi_lsp_remove_document`, and `examples/lsp_server.loi` derives a hidden shadow
path in the document's own directory (hash of the URI, `.loi-lsp-<hash>.loi`).
It writes there, checks there, publishes diagnostics for the original URI and
deletes the shadow immediately. Keeping the shadow beside the original avoids
breaking relative imports such as `import "../stdlib/std.loi"`. A regression test
asserts that the client's file is byte-for-byte unchanged and that no shadow
survives the notification.

## L7 follow-up — standalone LSP and WebAssembly preview

The first preview used `generate_audio(-> samples)`. A `->` parameter is a fresh
output, so codegen zeroes the incoming slice and the first `out[i]` aborts with
`loi: slice index out of bounds at 170:9`; the canvas stayed black because the
loop never reached `BeginDrawing`. The caller already allocates the buffer once,
so the flow now borrows it with `<->` and writes in place.

The browser also logged `Cannot read properties of undefined (reading 'buffer')`
from raylib's miniaudio `onaudioprocess` on every tick. Emscripten had not yet
published `Module.HEAPF32` when miniaudio started its deprecated
`ScriptProcessorNode`. Since the examples play through WebAudio directly,
`examples/sound_shim.c` now exposes `loi_init_audio_device` /
`loi_close_audio_device` as no-ops on Emscripten and real raylib calls natively.
The prebuilt `website/web/audio_visualizer.*` and `sound_synth.*` bundles were
rebuilt; a headless browser probe reports no page errors, `audioState: running`,
`playing: true` and an empty program output panel.

For the LSP, `examples/lsp_server.loi` plus `tools/build_lsp_server.sh` required
the user to know a separate build command while `cargo build` only produced the
compiler. `src/bin/loi-lsp.rs` now makes the server a normal Cargo binary next to
`loi`: it embeds the Loi source and shims, caches a compiled server keyed by a
FNV fingerprint of those sources, and execs it with `LOI_COMPILER` pointing at
the sibling compiler. The protocol, capabilities and shadow-file safety are
unchanged; the playground prefers the binary when available and still falls
back to compiling the example for compiler-only checkouts.

## Block L8 — source-level warnings

### Imported bindings were reported against the checked file

Attempted design: run the unused-binding lint on the flattened `Program` passed
to the checker, as `check_with_warnings` first did. Checking an empty main file
that imports `stdlib/hash.loi`, `stdlib/json.loi`, `stdlib/jsonrpc.loi` and `stdlib/lsp.loi`
produced, with the main file's path and line numbers:

```text
warning: unused loop variable 'i'
  --> main.loi:53:5
   |
53 |
   | ^^^
```

Those bindings belong to library flows; the single-file diagnostic renderer has
no source text or path for them, so the warning pointed at unrelated lines of
the file the user opened. The requirement is to lint the unflattened AST of the
checked file only: imports are dependencies and their warnings need their own
source and path to be actionable. `check_with_warnings_from` now checks the
merged program for errors but takes warnings from the primary file's own AST,
and tests assert that an unused loop variable in an import stays quiet while a
warning in the checked file is still published with that file's path.

## Block L9 — editor completion

### Completion on a checked program hid names in half-typed buffers

The first idea was to list names from `check` output. Editors request completion
while an expression is incomplete, so the buffer often does not check at all and
the useful candidates disappear behind a parse error. `src/complete.rs` now
tokenizes the raw source directly and returns keywords, locals, module names,
types and intrinsics from the tokens around the requested position. It never
runs the checker, so an unfinished program still yields candidates; type names
are not mistaken for variables because `<-` and `->` are lexed as distinct
arrows.

### The check shadow could not double as the completion buffer

Diagnostics deliberately delete `.loi-lsp-<hash>.loi` after each check, so a
completion request arriving later found only the stale on-disk file and offered
the old binding. The server now writes `didOpen` / `didChange` text to a second
cache (`loi-completion-<hash>.txt` under `LOI_LSP_CACHE_DIR` or `/tmp`) and reads
that for completion; `didClose` removes it. The failing-first evidence was a
request after `didClose` returning the cached `alpha` instead of the on-disk
`beta`.

### `<->` extern parameters use the `LoiSlice*` ABI

`loi_lsp_read_document` was declared in C as taking `LoiSlice data` by value,
but an Loi `<-> [u8]` generates a pointer to the slice struct. The mismatch
corrupted the stack and the server died with `*** stack smashing detected ***`
as soon as a completion request came in; ASan could not be used because this
container's address space is too small for its default shadow mapping. The shim
now takes `LoiSlice* data` and dereferences it, matching `process_read_stdout`
and the other mutable-slice bindings. A temporary `eprint` trace located the
crash between `completion_cache_path` and `process_spawn_args`; it was removed
after the fix.

### LSP diagnostics have no `help` field

The compiler attaches spelling suggestions as a `help` field on `Diagnostic`,
which LSP clients never display. Rather than invent an extension the editors do
not understand, `stdlib/lsp.loi` appends it to the human-readable message with a
colon: `unknown variable 'missng': did you mean 'missing'?`. The end-to-end test
pins the exact string.

### The LSP repeated `[]` after declarations moved to `{}`

A user changed `shape` declarations to braces and the editor kept suggesting
`[]` again. The underlying cause was not a stale LSP cache: `parse_shape`
accepted braces but `parse_mark` and `parse_choice` still required brackets,
so both the compiler and the server reported `expected '[' to open a mark body`.
The failing-first tests were `parses_brace_mark_and_choice_declarations`,
`formats_mark_choice_and_is_stably`, and
`mark_and_choice_brace_declarations_type_check`, all failing with that exact
message. The parsers now accept `{}` canonically and still accept `[]` for
migration, while `pretty` and `loi fmt` emit only `{}`. The project now has one
body delimiter for `shape`, `mark` and `choice`; the old LSP hint disappears
because the compiler no longer asks for brackets.

### Stale test expectations after the earlier shape-brace commit

The full gate inherited several expectation files that still described the
pre-`1e3351c` sources: error corpus lines/columns, the reference program token
count, the LSP `initialize` capability payload, and `stdlib/os.loi:20` for a linker
diagnostic whose declaration had moved to line 19. Each failure was a test-only
drift, not a compiler regression; the exact command output named the mismatched
file and expected/actual value. The expectations were refreshed to the current
canonical sources before this change could be committed.

## Code as value — metaprogramming limits

### `unquote` inserts literals, not arbitrary syntax

Attempted design: unquote a slice constant to build a statement, and unquote a
`quote` result from inside another `quote`. The exact diagnostic help is:

```text
a 'Code' value cannot be unquoted as an expression; use 'splice'
```

`unquote` evaluates its inner expression at compile time and reconstructs the
result in the quoted block. Integers, unsigned integers, floats, bools,
string/cstr values, slices and shapes have a literal form, and marks/choices are
rebuilt as their value expressions (Frente 5, 2026-12-01). A nested `Code` value
is a block, so it must be inserted with `splice`. The positive example is
`examples/code_as_value.loi`; the negative case is pinned in `tests/checker.rs`.

Language requirement for lifting the limit: expression-level AST splicing
(`unquote_ast`) with a defined precedence contract. Not planned.

### Quoted names resolve at the splice site

A `quote` block is inserted before checking, so an identifier written inside it
binds wherever the `splice` appears. Attempting to give each template its own
private namespace would need hygiene, generated names and scope capture rules.
For now the template author must choose names that are valid at every splice
site, exactly as with a hand-copied block. This is documented in `LOI_SPEC.md`
§5.1b rather than treated as a compiler bug.

### `Code` has no runtime representation

`Code` is a compile-time value. A `comptime flow` that produces `Code` is pure
and is stripped before C and LLVM emission. Storing a `Code` in an ordinary
local, shape field, global with runtime emission, or returning it from a normal
flow would require a runtime AST representation and ABI, which the language
does not have. A template is produced at compile time and consumed by a
`splice` in the same compilation; its arguments must be compile-time constants.

### Expansion precedes generics and checking

`splice` is resolved before monomorphization and the checker. A quoted block
cannot refer to a type parameter of an enclosing generic flow as if it were a
runtime type, and diagnostics for an expanded statement point at the quoted
source rather than at a generated call. Moving expansion after checking would
allow more introspection but would require the checker and linter to understand
`Code` nodes and would duplicate the ownership rules. The current order keeps
one path for all later phases.

## Block P — package layout and re-exports

### Compatibility facades needed distinct aliases

A program importing both `stdlib/json.loi` and the new broad `stdlib/encoding.loi`
reached `open import "encoding/json.loi"` through two paths and reported
`duplicate module alias 'json'`. The resolver binds one name per import, so
each facade now gives its re-export an explicit alias (`json_api`,
`jsonrpc_api`, `option_api`, ...). The alias is local to the facade; the
re-exported declarations keep their original owner and C symbol. Packages
themselves still use plain `open import` because their internal file names are
distinct.

### Sealed FFI helpers are not part of a package surface

`stdlib/net/tcp.loi` first called `loi_net_close`, `loi_net_tcp_connect`,
`loi_net_send` and `loi_net_recv` directly from `net/socket.loi` and failed with
`is sealed in module 'socket'`. That was intentional: those raw bindings are
the FFI edge. The higher-level file now calls the open wrappers
(`net_close`, `net_tcp_connect`, `net_send`, `net_recv`), so the shim stays at
one boundary and ordinary code never needs the foreign names.

### Broad imports pull in every shim

Importing the broad `stdlib/net.loi` also loads its TCP re-exports, so a program
that only parses addresses must link `stdlib/net_shim.c` even when it never calls
a socket. The fix is a narrow import such as
`import "stdlib/net/address.loi"` and `import "stdlib/net/udp.loi"`; both live in the
pure layer. This is a property of textual imports, not a hidden search path,
and is documented in `SINTAXE.md` alongside the package table. With opt-in
`--auto-c-source`, the same imported declarations determine which shim files are
candidates; narrow imports remain the way to avoid pulling those externs into a
build.

### Library outside the project tree

A source file outside the compiler repository has no `stdlib/` ancestor, so a
logical import such as `std::fmt` reports `unknown package`. The explicit fix is
`--lib-dir /path/to/loi/lib` on `check`, `gen` or `build`; it is repeatable and
checked after the project's own `stdlib/`. This was chosen over auto-detection from
the executable to keep the playground and LSP isolated (see `DECISIONS.md`).
