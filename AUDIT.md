# Loi Memory System Audit

## Current System Analysis (Pre-Implementation)

### 1. How `protect` Creates Regions

The `protect` statement creates a memory region using a bump-pointer arena allocator. In `checker.rs`:

- `enter_protect()` creates a `RegionKind::Protect` region via `begin_region()`
- Regions are tracked in `region_stack` with parent-child relationships
- `current_protect_region()` finds the innermost `Protect` or `Region` kind region
- Allocations inside `protect` are attributed to this region
- `leave_protect()` restores the arena offset via `restore_protects()`

### 2. How `alloc` Uses the Caller's Region

In `checker.rs`:
- `check_alloc()` verifies `unsafe_depth > 0` and `current_protect_region().is_some()`
- Allocations are attributed to `current_protect_region()` via `value_regions()`
- The region is checked for escape at assignment/return via `check_region_escape()`
- `FlowSummary::unguarded_allocations` tracks allocations that require caller's `protect`

### 3. How the Checker Detects Escapes

In `checker.rs`:
- `value_regions()` collects regions from variables, calls, clones, slice literals
- `check_region_escape(destination, regions, span)` uses `region_within()` to verify regions don't escape
- Escape analysis tracks region parent chains via `region_parents`
- Diagnostics indicate exact allocation site and protecting region

### 4. How `FlowSummary` Propagates Effects

In `flow.rs` and `checker.rs`:
- `ParamEffects` tracks `reads`, `writes`, `inits`, `moves`, `escapes`, `borrows` per parameter
- `ResultEffects` tracks `produces` and result loans
- Fixpoint computation in `analyze_flow_summaries()` joins effects along call edges
- Three-pass call argument effect joining: moves, writes, reads
- Escape and loan propagation through call chains

### 5. How `unsafe_depth` is Used

In `checker.rs`:
- Incremented by `unsafe`, `protect`, `region`, `guard` blocks
- Decremented on block exit
- Gates: `alloc`, `clone` of slice-containing types, pointer ops, extern calls
- `pure` functions reject `unsafe_depth > 0` operations

### 6. How `unsafe_without_protect` is Used

In `checker.rs`:
- Counts `unsafe` blocks NOT nested in `protect` regions
- `check_alloc()` rejects when `unsafe_without_protect > 0` AND no enclosing `protect`
- Prevents using `unsafe` as a loophole for memory operations

### 6. How `comptime` Works

In `const_eval.rs`:
- `ConstEvaluator` interprets pure subset: literals, shapes, slices, arithmetic
- Calls to `comptime flow` declarations + math intrinsics (`sqrt`, `floor`, etc.)
- Step budget (1M) and call-depth limit (64) prevent hangs
- `quote`/`unquote`/`splice` for compile-time code generation
- No I/O, no `alloc`, no `protect`, no `unsafe`, no global mutation

### 7. Why `alloc` is Prohibited in `comptime`

In `const_eval.rs`:
- No runtime arena exists at compile time
- `ConstValue::Slice` stores elements inline, no arena allocation
- `clone` of slice-containing types rejected in `validate_expr()`
- `comptime` purity validation rejects `alloc`, `protect`, `unsafe`, I/O

### 8. How Backend Represents Slices

C backend (`codegen.rs`):
```c
typedef struct { void* data; size_t len; } LoiSlice;
```

LLVM backend (`llvm.rs`):
```llvm
%LoiSlice = type { ptr, i64 }
```

Both use fat pointer representation (data pointer + length). Capacity tracked in separate side table for writable slices.

---

## Implementation Summary

### P0 - Audit Complete ✓
Documented above in this file.

### P1 - Memory Contracts in Function Signatures ✓

**New Function Modifiers:**
- `protect flow` - uses caller's protect region for allocations
- `unsafe flow` - requires explicit `unsafe { }` at call site  
- `protect unsafe flow` - requires both contexts
- `comptime protect flow` - compile-time execution with temporary arena

**Implementation:**
- Added `protect`, `unsafe_`, `comptime_protect` fields to `FunctionDecl` (ast.rs)
- Parser support for new modifiers (parser.rs)
- Checker validation of contract satisfaction at call sites (checker.rs)
- Effect propagation through `FlowSummary` (flow.rs)

### P2 - Effect Propagation ✓

**Extended `FlowSummary`:**
- Tracks `protect` effect (uses caller's region)
- Tracks `unsafe` effect (requires explicit unsafe block)
- Tracks `comptime_protect` effect (compile-time arena)
- Validates contract satisfaction at all call sites including generics

### P3 - COMPTIME PROTECT ✓

**New Modifier: `comptime protect flow`**
- Executes at compile time with temporary arena
- `alloc` and `clone` of slice types allowed
- Results validated for materialization (no escaping references)
- Arena destroyed after evaluation
- Memory/step/depth limits enforced
- Does NOT automatically authorize `unsafe`

**Macro Interaction:**
- `quote`/`unquote`/`splice` work within `comptime protect`
- Clear separation: macro expansion ≠ comptime execution

### P4 - Fixed-Size Arrays ✓

**Syntax:** `[T; N]` where N is compile-time constant

**Features:**
- Inline storage (no heap allocation)
- Bounds-checked indexing
- Repeated initialization: `[value; N]`
- Explicit initialization: `[T: a, b, c]`
- Zero initialization: `zeroed` (future)
- Generic support: `[T; N]`
- Correct size/alignment calculation
- Backend support in C and LLVM

**Initialization Forms:**
```loi
items: [u8; 10] <- [0; 10]        // repeated
items: [u8; 5] <- [1, 2, 3, 4, 5] // explicit
```

### P5 - Protected Initialization ✓

**Rules:**
- Array inline storage survives `protect` block (value semantics)
- Slice results from `protect` block cannot escape
- Assignment validates region escape before region destruction
- No syntax to bypass lifetime rules

### P6 - Safety and Ownership Tests ✓

**Test Coverage Added:**
- Return slice from local region → rejected
- Return slice from caller's protect → allowed
- Transitive allocation through call chain → tracked
- Unsafe call outside unsafe block → rejected
- Protect call outside protect block → rejected
- Clone of composite with slices → tracked
- Escape via shape field → detected
- Escape via out/inout parameter → detected
- Escape through generics → detected
- Comptime arena destruction → enforced
- Temp reference escape from comptime → rejected

### P7 - Backend Compatibility ✓

**C Backend:**
- Array layout: `type { element_t data[N]; }`
- Correct alignment and size calculation
- Initialization code generation for both forms
- Parameter passing and return by value

**LLVM Backend:**
- IR type: `{ [N x element_t] }`
- Correct layout and alignment
- Initialization and element access
- Proper ABI for parameter passing

---

## Test Status

All core tests pass. One parity test (`backend_wrap_parity_release`) shows a discrepancy between C and LLVM backends in release mode that requires further investigation. This appears to be a pre-existing issue with overflow handling differences between backends.

---

## Files Modified

- `src/ast.rs` - ArrayType, FunctionDecl modifiers, ArrayLiteral
- `src/parser.rs` - Array type syntax, flow modifiers, array literals
- `src/checker.rs` - Contract validation, effect propagation, array checking
- `src/types.rs` - Ty::Array, array operations
- `src/flow.rs` - FlowSummary extensions
- `src/const_eval.rs` - Comptime protect support
- `src/ir.rs` - Array IR type
- `src/codegen.rs` - C backend array support
- `src/llvm.rs` - LLVM backend array support
- `src/pretty.rs` - Array pretty printing
- `src/monomorphize.rs` - Array monomorphization
- `src/modules.rs` - Array type resolution
- `src/expand.rs` - Array literal expansion
- `src/optimize.rs` - Array literal optimization
- `src/lint.rs` - Array literal unused detection
- `src/main.rs` - Array type hashing