# Examples

All programs here are runnable with `loi build examples/<name>.loi -o <name>` unless
the file header says otherwise (some need `--backend llvm`, a C wrapper file, or an
external library such as raylib or sokol).

## Language basics

- `language_basics.loi` — strings, slices, globals, imports, minimal stdlib.
- `flow_syntax.loi` / `particles.loi` — canonical Flow Syntax reference (256 particles).
- `tictactoe.loi` — marks, choices, slices, deterministic self-play.
- `geometry.loi`, `ordering.loi`, `views.loi`, `marks.loi`, `choices.loi`.
- `iteration.loi`, `options_results.loi`, `handles.loi`, `guard_resources.loi`.
- `contracts.loi`, `effects.loi`, `code_as_value.loi`, `meta_code.loi`.
- `comptime_protect.loi`, `cfg_attributes.loi`, `literal_range_error.loi`,
  `negative_index_error.loi`, `constant_folding_error.loi`, `cycle_interface.loi`.

## Standard library

- `std_io.loi`, `std_text.loi`, `std_color.loi`, `std_collections.loi`.
- `stdio_frames.loi`, `json_builder.loi`, `json_rpc.loi`.
- `handles.loi` (linear `File` resource).

## Packages

- `package_core.loi`, `package_encoding.loi`, `package_math.loi`,
  `package_net.loi`, `package_os.loi`, `package_runtime.loi`, `package_std.loi`.

## Systems and modules

- `systems.loi`, `module_mangling.loi` (+ `_local`/`_remote`).
- `process_run.loi`, `lsp_server.loi`.
- `recent_features.loi`, `llvm_scalars.loi`, `llvm_slices.loi`.

## Graphics, audio and web

- `raylib_window.loi`, `raylib_web.loi`, `text_editor.loi`, `mini_minecraft.loi`.
- `audio_visualizer.loi`, `sound_synth.loi`.
- `sokol_example.loi`, `sokol_window.loi`.

## Metaprogramming and generics

- `generic_choice.loi`, `generic_choice_syntax.loi`.

## Layout and concurrency-style demos

- `layout.loi`, `math_demo.loi`, `views.loi`.

## Shims (C helpers)

- `stdlib/ffi_wrap.c` is the single manual C wrapper; build with `--c-source stdlib/ffi_wrap.c` when the header asks for it.

Negative examples (`*_error.loi`) are expected to fail `loi check` and are used as
regression fixtures.
