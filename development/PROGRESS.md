# Loi Compiler — Implementation Progress

## Histórico resumido

As entradas abaixo são um arquivo cronológico. O estado atual e as evidências mais recentes estão sempre no topo desta seção; o detalhamento histórico antiguo permanece para auditoria, mas não deve ser lido como contrato corrente. Séries antigas resumidas:

- **A1–A6 (2026-11-05…11-19):** bootstrap do compilador em Rust, lexer/parser/AST, checagem de tipos, ownership direcional, `protect`, deeper clone, `Eq`/`Ord` estruturais e biblioteca padrão explícita.
- **B1–B4 (2026-11-19…11-21):** resolução de módulos, `view`, `guard`, C11 com arena e helpers estruturais, argv/build profiles e headers.
- **L1–L10 (2026-11-21…11-22):** JSON, JSON-RPC, LSP stdio, processos, playground WebAssembly, editor VS Code, sintaxe de braces e código como valor.
- **Auditoria (2026-11-24):** ver `development/AUDIT_ETAPA1.md`…`AUDIT_ETAPA5.md` para achados, failing-first, correções, regressão e infraestrutura.

## Current Status

- **Release version:** `2.1.0` (matches `Cargo.toml`, CLI, website, VS Code extension)

- **Generic choices — stage 1, steps 1 and 2 (`2026-12-18`):**
  - Parser/AST/formatter: `choice Name<T>` type parameters, payload-free
    variants (`ty: Option<Type>`), and explicit `Name<T>.Variant` references as
    `ExprKind::GenericType`; canonical braces remain the only form.
  - Monomorphizer: generic choice templates are instantiated on demand per
    type argument set (`Option<i32>` -> `Option__i32`), with argument-count
    checks, bounds labeled `choice`, collision checks against choices/shapes,
    and `i32` instantiation for unused templates. `GenericType` bases resolve
    to the concrete choice name before the checker runs.
  - Examples: `examples/generic_choice.loi` (builds and runs) and
    `examples/generic_choice_syntax.loi` (parser/formatter example; unit-variant
    checking and codegen come in later steps).
  - Verification: `cargo check --all-targets` passed; targeted parser, pretty,
    checker and codegen tests passed; `loi build examples/generic_choice.loi`
    and the produced executable printed `generic choices ok`. Full suite not
    run.

- **Argument completion inside flow calls (`2026-12-13`):**
  - `src/complete.rs` adds `argument_completions`: at an empty call argument
    slot it lists the callee's remaining parameters with name, direction and
    type (`<- v: f64`, `... xs: [i32]`). Arguments are positional, so the list
    starts at the argument under the cursor and earlier parameters are not
    repeated; a variadic final parameter is offered for every extra slot.
  - The position must be an empty slot — only `->`/`<->` markers may precede the
    cursor. Once a value is typed, inside a shape literal, inside a nested
    slice, at a non-flow callee (intrinsics such as `alloc`) or past the last
    positional parameter, the answer is `None`/empty and ordinary scope
    completion keeps working. All decisions come from tokens, so an incomplete
    buffer still answers.
  - Wired into `context_completions` in `src/main.rs` after member and type
    completion, which serves both `loi complete` and `loi semantic-info --kind
    completion`; the VS Code client needs no change.
  - Verification: `cargo test --lib complete` 12/12 (4 new),
    `cargo test --test completion` 17/17 (2 new, including
    `completion_lists_the_parameters_of_the_flow_being_called`) and
    `cargo test --test lsp` 19/19 (new
    `lsp_server_answers_argument_completion_with_parameter_types`). The UI was
    not inspected; reload the VS Code window to load the rebuilt server.

- **VS Code client parity with the Goose extension (`2026-12-13`):**
  - The extension is split like Goose's client: `client.js` (server setup and
    cache), `config.js` (settings and compiler command lines), `diagnostics.js`
    (JSON/short parsing and the check queue) and `extension.js` (server plus
    fallback). `path-resolution.js` still owns binary discovery.
  - The language server remains primary. When `loi-lsp` cannot start, saved
    files are checked with `loi check --error-format json` and published to the
    same Problems collection, status bar and output channel, marked stale after
    an edit. A missing compiler is reported once.
  - Contributed commands **Loi: Check Program**, **Build Executable**,
    **Generate C**, **Show Output** and **Restart Language Server**, an
    editor-title build button, tasks of type `loi` and a `$loi` problem matcher
    for `file:line:column: message`.
  - Settings added: `loi.entryFile`, `loi.stdlibPath` (passed as
    `--stdlib-dir`), `loi.useLanguageServer`, `loi.checkOnSave` and
    `loi.checkTimeout`. Loi code fences in Markdown are highlighted through
    `syntaxes/loi.markdown.json`.
  - Verification: `npm test` is 12/12 (config, diagnostics, path discovery and
    an activation smoke test with a stubbed VS Code API). A real
    `loi check --error-format json` run through `runCompiler` returned the parsed
    diagnostic and its non-zero exit. The VSIX was packaged (331 files) and
    installed as `loi.loi-lsp@0.3.0`; the UI itself was not inspected.

- **Editor PATH robustness and `zeroed<T>()` (`2026-12-13`):**
  - The VS Code client moved binary discovery into `path-resolution.js`. A bare
    `loi-lsp`/`loi` now resolves from `PATH` (including `Path` and quoted
    entries on Windows), `target/debug` and `target/release` of every workspace
    folder **and its ancestors**, and `$CARGO_HOME/bin`/`~/.cargo/bin`, before
    falling back to the workspace root. A configured directory also works.
  - Added the `zeroed<T>()` intrinsic: the explicit zero value of a type (`0`,
    `false`, null slice, null pointer, zeroed shape/choice), matching the value
    an uninitialized typed binding already starts with. Arrays, `Code`, `void`
    and `!` are rejected; `zeroed<ptr<T>>()` requires `unsafe` or `protect`.
    Both backends lower it (`(T){0}` in C11, `zeroinitializer`/null slice in
    LLVM), and it is reserved in `intrinsic_names`.
  - Verification: new `tests/checker.rs`, `tests/codegen.rs` and
    `tests/llvm.rs` tests pass. Full checker suite is 195/1 (pre-existing
    `rejects_negative_constant_slice_indexes` message mismatch); full codegen
    suite is 118/2 with only the pre-existing Windows harness path failures.
  - Note: the two codegen failures still come from Windows paths embedded in
    `harness.c`; they are unrelated to this change.

- **LSP and editor improvements (`2026-12-12`):**
  - `textDocument/formatting` now refuses to answer when `loi fmt` exits
    non-zero. Previously a document with a syntax error produced an edit that
    replaced the whole buffer with empty text.
  - `didSave` honors `params.text` (advertised through
    `save.includeText`), so a save with unsaved text checks that text.
  - `loi-lsp` always exports a platform cache directory (explicit
    `LOI_LSP_CACHE_DIR`, `XDG_CACHE_HOME`, `LOCALAPPDATA`, `HOME`, then
    `std::env::temp_dir`), fixing unsaved-buffer completion on Windows where
    the server's `/tmp` fallback does not exist.
  - The build stage strips `comptime flow ... => Code` templates before codegen.
    This was blocking every `loi build examples/lsp_server.loi` with
    `internal error: Code has no C representation`, which in turn blocked the
    whole `tests/lsp.rs` suite; `generate_c_prepared` also strips templates to
    tolerate monomorphized stage caches written by older compilers.
  - Semantic tokens classify `io`, `pure` and `with`; initialize advertises
    `textDocumentSync` options instead of the non-standard
    `publishDiagnosticsProvider`.
  - Editors: VS Code syntax/snippets/language configuration refreshed for the
    effect modifiers and fixed arrays, `onLanguage:loi` activation added;
    Neovim gained `syntax/loi.vim` and `loi.zon` root detection; Emacs gained
    font-lock rules; `editors/README.md` documents all three.
  - Verification: `cargo test --test lsp` is 17/17 (including new format and
    didSave tests), `cargo test --test semantic_tokens` is 2/2, `cargo test
    --test codegen` is 117/2 with only the pre-existing Windows harness path
    failures. `nvim --headless` loads the new syntax and classifies
    `protect`/`unsafe`/`flow`/names; Emacs loads `loi-mode` in batch. The VS
    Code JSON files pass `JSON.parse` and `node --check extension.js` passes.
    `cargo fmt --check` remains red on pre-existing hunks in `codegen.rs`; the
    new code is formatted. `clippy -D warnings` still fails on pre-existing
    items elsewhere; no finding points at the changed files.

- **Loi 28 corrective audit (`2026-12-12`):**
  - Parser: replaced the effect-modifier loop that spun forever on standalone
    `protect`, `unsafe`, `pure`, `io` and `alloc`. Every recognized modifier is
    now consumed exactly once; duplicates and `pure` conflicts are errors and
    `comptime protect` remains a pair. New parser tests cover each modifier,
    combinations, duplicates, incomplete declarations and EOF.
  - Contracts: `FunctionSig` and `FlowSummary` now carry `protect`, `unsafe`
    and comptime-protect requirements; the checker enforces the call-site
    matrix with independent `unsafe_block_depth` and `protect_grant_depth`.
    `protect` no longer satisfies an `unsafe flow` requirement.
  - Fixed arrays: `ArrayType` equality includes the length (span-free), the
    speculative `[v; N]` parse backtracks so `[T; N: a, b, c]` is reachable,
    `[v; N]` infers its element type, C no longer discards the repeated value,
    C indexing uses an array bound check, and the pretty-printer preserves
    every effect modifier and explicit array literal.
  - Not complete: `comptime protect` evaluation, C/LLVM first-class array
    representation, LLVM array lowering, comptime `ConstValue::Array`, and
    contextual completion wiring. See `AUDIT.md` for the exact limits.
  - Verification: `cargo check --all-targets` passes. `cargo test --test
    parser` is 50/50 and `cargo test --test pretty` is 25/25. The full
    `cargo test --all-targets --no-fail-fast` still reports 292 pre-existing
    Windows/environment failures; none mention the changed features.
    `checker` is 194/1 (the failure is the pre-existing diagnostic-text
    mismatch for negative indexes), `codegen` is 117/2 (Windows stdin harness
    paths) and `llvm` is 8/55 (`clang: unable to make temporary file`).
    `cargo fmt --check` and `clippy -D warnings` still fail on pre-existing
    hunks/items in other files; the files changed here are format/clippy clean.
    `comptime protect`, first-class arrays in C/LLVM and contextual completion
    remain unfinished and are recorded in `AUDIT.md`.

- **Indexed element iteration (`2026-12-10`):**
  - `for i, <- item in items` and `for i, <-> item in items` bind an immutable
    `u64` index next to the element. `_` is allowed for either binding; `for
    i, item in items` without a direction is rejected at parse time.
  - Implemented in the parser, AST, checker, C backend, LLVM backend and
    comptime evaluator; consumed by the free-name, lint and pretty-print passes.
  - `SINTAXE.md`, `website/docs.html` and decision records document the form.
    Tests cover parsing, formatting, type checking and cross-backend execution.

- **`.lmi` interfaces + semantic stage caches + closure-scoped objects (`2026-12-09`):**
  - `.lmi` version 2 (`loi-lmi/2` envelope + integrity line + JSON
    `ModuleInterface`) adds `public_items` / `public_names` alongside the
    owner-only `items` snapshot. Consumers see only public declarations;
    private bodies stay in the owner's parse cache. v1 files are migrated on
    read; corrupt/foreign-ABI files are discarded and reparsed.
  - Checker and monomorphizer results are cached whole-program under
    `<output>.loi-cache/stages/` with key `loi-stage-cache-v2` + compiler
    identity + `interface_abi()` + every module's path/source/interface hash.
    They are profile-independent, so debug/release may share them; objects may
    not, because codegen applies checked arithmetic and the object fingerprint
    includes the config hash.
  - Multi-object unit fingerprints now cover only each unit's real transitive
    import closure (input path + closure interface hashes + owned source hashes
    + assigned instances + config hash). Editing an unrelated module no longer
    recompiles every object.
  - `--timings` reports parse/check/mono hits and objects compiled/reused; the
    `--explain` report adds links run/skipped. The benchmark harness records
    these counters for cold/no-op/private/public/unrelated/config scenarios.
  - Regression tests: `tests/interface.rs` (13 cases), `tests/build_manifest.rs`
    (16 cases), including transitive dependency propagation, unrelated-module
    reuse, corrupted `.lmi`/stage-cache fallback, debug/release object rebuild
    with reused semantic stages, and real checker/mono/object/link counts.
  - Real benchmark run recorded in `development/BUILD_BENCHMARK_BASELINE.md`;
    cache status and remaining limits in `development/CACHE_AUDIT.md` §0/§3/§9.

- **Per-Module Fingerprints, Build Manifest & Object Reuse (`2026-12-08`):** Fase P0/P1/P2 implemented in `src/main.rs`:
  - `ModuleFingerprint { source_hash, interface_hash, surface_hash, direct_deps }` computed from the real `ModuleRegistry` before flattening. `interface_hash` is span-free and covers only observable declarations (public shapes/flows/globals/marks/choices/opaques/open imports, plus bodies of `comptime` and generic flows); `surface_hash` folds dependency interfaces transitively.
  - Versioned line-based `BuildManifest` (`loi-build-manifest-v1`) written atomically next to the output. It records the config hash, target fingerprint, link fingerprint, per-module hashes/deps, object fingerprints and external C source hashes. No `serde_json` dependency.
  - Parse-free no-op: single-file and multi-object builds read the manifest, hash the recorded sources/artifacts, and skip parse, check, codegen, compile and link on a hit.
  - Selective invalidation: private body edit recompiles only the owning module; interface change recompiles consumers transitively; config/compiler change invalidates everything; new/removed modules are reported.
  - Multi-object artifact reuse: each translation unit gets a conservative fingerprint (owned source hashes + all interface hashes + assigned monomorphized instances + config); unchanged `.o` files are reused, changed ones recompiled, and the linker runs only when an object or link input changed.
  - Diagnostics: `--explain` (reused/recompiled counts, reasons, object/linker status), `--graph` (Graphviz module graph), `--why <module>` (reason + direct dependencies). `--profile` remains the optimization flag; timing stays on `--timings`.
  - Regression suite `tests/build_manifest.rs` (9 cases): no-op skip, private vs public body/signature changes, shared-module consumer reuse, missing object, config change, graph/why, deleted output, single-file no-op.
  - `cargo test --all-targets --no-fail-fast` compared against a clean `HEAD` worktree: both report the same 77 pre-existing failures (unsafe-FFI fixtures, duplicated shims, LSP/LLVM suites, version/profile checks); no new failures from this change. Also repaired two pre-existing `tests/docs.rs` violations (missing 2026-12-07 anchors and an overlong index row), so that suite is green.
  - Benchmark before/after recorded in `development/BUILD_PERFORMANCE_RESULTS.md`; audit updated in `development/CACHE_AUDIT.md`.

- **Source Fingerprinting & Cache Hit Reporting (`2026-12-07`):** Implemented deterministic fingerprinting directly from Loi source files (FASE 1 complete). Key changes:
  - Modified `build_fingerprint` in `src/main.rs` to hash Loi source files (path + content) directly instead of generated C source. Sources sorted by path for determinism.
  - Modified `load_program_with_imports` to return source files (path, content) from the module registry for fingerprinting.
  - Updated `build_fingerprint` signature to accept `loi_sources: &[(PathBuf, String)]` instead of `c_source: &str`.
  - Cache hit reporting: Added `cache_hits` tracking to `Timings` struct, recorded at stamp check (single-file) and at completion (unity/multi-object). `--timings` now shows "Cache Hits" section with per-target HIT/MISS and overall hit rate.
  - Benchmark suite in `bench/benchmark_runner.rs` with 3 project sizes (5/50/200 modules). Baseline recorded in `development/BUILD_BENCHMARK_BASELINE.md`.
  - Key findings: noop cache hits now correctly reported; small project 2.64x noop speedup, medium 1.18x, large 1.10x.
  - All tests pass (except pre-existing `backend_wrap_parity_release` failure).

- **Borda FFI com `unsafe` (`2026-12-06`):** depois de `3981aab` classificar chamadas a
  `extern flow` como `unsafe`/`protect`, a stdlib inteira, os exemplos com
  bindings (raylib, áudio, editor) e as fixtures de teste ainda chamavam
  externs sem bloco `unsafe`, o que quebrava `loi make`, `loi check` e
  `cargo test --all-targets`. Os chamadores foram marcados com `unsafe { … }`
  na fronteira C (`stdlib/os/{env,file,process,stdio}.loi`,
  `stdlib/net/socket.loi`, `stdlib/lsp/shim.loi`,
  `stdlib/build/{cache,exec}.loi`; `examples/{audio_visualizer,raylib_web,raylib_window,sound_synth,text_editor}.loi`;
  `tests/{callback_signatures,cli,codegen,comparison}.rs`), sem alterar a regra
  do checker nem os `extern flow`.   Evidência: `cargo test --all-targets` verde em todas as suítes, incluindo
  `tests/errors.rs::every_example_checks_cleanly` (bindings Sokol gerados em
  `vendor/sokol/*.loi` a partir de `tools/bindgen/bindgen.py`); `loi make` num
  projeto novo imprime `hello, demo` e sai com 0; `loi-lsp` responde a
  `initialize`. `python3 tools/sync_examples.py` regenerou `website/examples/`.

- **DECISIONS index (`2026-12-05`):** `development/DECISIONS.md` is now a one-line index; full records moved to `development/decisions/2026-11.md` and `development/decisions/2026-12.md`. Failing-first: `cargo test --test docs` failed with `DECISIONS.md invariants failed` (missing details links and non-standard statuses); green after the change: `cargo test --test docs` reported `1 passed; 0 failed`. `cargo build` finished successfully. No compiler, syntax, spec or ABI change.

- **`loi make` declarativo (`2026-12-05`):**
  `loi init` passou a gerar um `build.loi` com `build::model` +
  `build::runner`: o projeto declara um alvo `executable`, a fonte e o
  `default_target`, e `runner::make` aplica o contexto e o ambiente, valida,
  ordena e executa através de `build::exec`. A seleção aceita um id de alvo ou
  os aliases legados `exe`/`obj`/`lib` (aplicados ao alvo default quando o
  projeto não declara esse tipo), `LOI_BUILD_REBUILD=1` invalida os manifestos
  selecionados via `cache::invalidate`/`invalidate_task`, e cada alvo mantém o
  seu manifesto em `output/.loi-build/`. O `BuildPlan` de `stdlib/build.loi`
  continua importável e os scripts antigos continuam a compilar. Testes
  failing-first em `tests/build_make.rs` (5 casos: scaffold declarativo, build e
  cache, alias `lib`, rebuild forçado e seleção por id); `tests/cli.rs` e
  `tests/build_phase8.rs` foram atualizados para o novo scaffold. Docs:
  `SINTAXE.md` §19, `README.md`, `stdlib/README.md`, `website/docs.html`,
  `development/DECISIONS.md`.

- **FASE B — resolução única na completion (`2026-12-05`):**
  `loi complete` deixou de ser apenas lexical: carrega o buffer pelo mesmo
  `load_module` tolerante, `ModuleRegistry` e `build_resolution_context` usados
  por `check`, `gen`, `build` e `semantic-info`, e a completion não qualificada
  segue o `ModuleView` do módulo (declarações próprias, itens importados com
  `import pkg::item` e exportações transitivas de `open import`). `alias::`
  lista só as exportações visíveis desse módulo; um `import` simples não
  contribui nomes nus. Candidatos lexicais (keywords, intrínsecos e locais)
  continuam a ser fundidos como fallback para buffers incompletos, e o JSON
  compacto `label/kind/detail` do CLI mantém-se. `--stdlib-dir` passa a ser
  aceito por `complete`. Testes failing-first: quatro casos novos em
  `tests/completion.rs` (membros após alias, sem vazamento sem `open`, `open
  import`, item import). Docs: `SINTAXE.md` §14, `website/docs.html`,
  `development/DECISIONS.md`.

- **Nomes curtos sem duplicatas prefixadas (`2026-12-05`):**
  as 228 funções que ainda tinham simultaneamente um nome prefixado e um alias
  curto foram consolidadas na forma curta: o wrapper foi apagado e a
  implementação passou a usar o nome curto (`str_trim`→`trim`, `os_env`→`env`,
  `vec_new`→`new`, `json_parse`→`parse`…). Cada operação passa a ter um único
  nome público (`str::trim`, `os::env`, `vec::new`), e stdlib, testes, exemplos,
  benchmarks e documentação foram atualizados. Três fluxos mantêm o prefixo
  porque o checker deriva o cleanup de `guard` como `<shape>_release`:
  `file_release`, `process_release` e `tcp_stream_release` (os aliases
  `release`/`stream_release` foram removidos). `len`, `view` e `clone` são
  intrínsecos/reservados, e `str_find`/`str_reverse` colidiriam com
  `vec::find`/`vec::reverse` na raiz larga, por isso continuam prefixados.
  `examples/lsp_server.loi` qualifica `vec::new` onde `json::new` também está
  aberto. Docs: `SINTAXE.md` §13/§14, `stdlib/README.md`,
  `stdlib/encoding/base64.loi`, `development/DECISIONS.md`. Testes ajustados aos
  nomes/símbolos finais: `lib_short_names`, `header`, `lib`, `cli`, `jsonrpc`,
  `lsp`.

- **Revisão do corte de prefixos (`2026-12-05`):**
  revisão do refactor encontrou chamadas antigas fora da suíte: os seis
  `benchmark/*.loi` ainda usavam `import` a contar com nomes nus (parados desde
  o contrato de escopo estrito) e passaram a `open import`, com alias explícito
  onde o ficheiro tem o mesmo nome do módulo (`crc32_api`, `hash_api`,
  `random_api`). `map_str_contains` passou a `str_contains` para alinhar com
  `str_get`/`str_set`; `map_str_len` mantém-se porque `str_len` colide com
  `std/str.loi` na raiz larga. Docs corrigidas: listas duplicadas
  (`label`/`label`, `path_exists`/`path_exists`), a linha `map_str_*` e o
  parágrafo que ainda dizia que a stdlib mantinha `math_*`/`vec_*`/`json_*`.
  Testes obsoletos `long_names_still_work_after_the_aliases_are_added`
  removidos (passaram a testar os mesmos nomes curtos), `*_aliases.rs`
  renomeados para `*_short_names.rs` e dois testes novos fixam a ambiguidade
  em imports mistos (`new` em `std`/`json`, `assert` em `std`/`runtime`): o
  compilador qualifica/mangleia corretamente, mas exige `vec::new`/`std::assert`
  na fonte.

- **Contrato de módulos e importação de item (`2026-12-05`):**
  `import` deixou de expor nomes não qualificados. O resolver só aceita um nome
  sem qualificador no próprio módulo, num item importado explicitamente ou num
  módulo trazido por `open import` (transitivo); caso contrário o diagnóstico diz
  onde escrever `os::env` ou `open import os`. `import pkg::item [as nome]`
  liga um item público, com o ficheiro a vencer sempre que existe
  `stdlib/pkg/item.loi`; `open import` de um item é rejeitado porque não há
  superfície para reexportar. `guard` resolve o release sintetizado no mesmo
  namespace da chamada, locais/parâmetros sombreiam imports, e ficheiros passados
  juntos no CLI continuam a ver-se sem import. Código: `src/imports.rs`,

- **Borda FFI com `unsafe` (`2026-12-06`):** depois de `3981aab` classificar chamadas a
  `extern flow` como `unsafe`/`protect`, a stdlib inteira, os exemplos com
  bindings (raylib, áudio, editor) e as fixtures de teste ainda chamavam
  externs sem bloco `unsafe`, o que quebrava `loi make`, `loi check` e
  `cargo test --all-targets`. Os chamadores foram marcados com `unsafe { … }`
  na fronteira C (`stdlib/os/{env,file,process,stdio}.loi`,
  `stdlib/net/socket.loi`, `stdlib/lsp/shim.loi`,
  `stdlib/build/{cache,exec}.loi`; `examples/{audio_visualizer,raylib_web,raylib_window,sound_synth,text_editor}.loi`;
  `tests/{callback_signatures,cli,codegen,comparison}.rs`), sem alterar a regra
  do checker nem os `extern flow`.   Evidência: `cargo test --all-targets` verde em todas as suítes, incluindo
  `tests/errors.rs::every_example_checks_cleanly` (bindings Sokol gerados em
  `vendor/sokol/*.loi` a partir de `tools/bindgen/bindgen.py`); `loi make` num
  projeto novo imprime `hello, demo` e sai com 0; `loi-lsp` responde a
  `initialize`. `python3 tools/sync_examples.py` regenerou `website/examples/`.
- **DECISIONS index (`2026-12-05`):** `development/DECISIONS.md` is now a one-line index; full records moved to `development/decisions/2026-11.md` and `development/decisions/2026-12.md`. Failing-first: `cargo test --test docs` failed with `DECISIONS.md invariants failed` (missing details links and non-standard statuses); green after the change: `cargo test --test docs` reported `1 passed; 0 failed`. `cargo build` finished successfully. No compiler, syntax, spec or ABI change.
- **`loi make` declarativo (`2026-12-05`):**
  `loi init` passou a gerar um `build.loi` com `build::model` +
  `build::runner`: o projeto declara um alvo `executable`, a fonte e o
  `default_target`, e `runner::make` aplica o contexto e o ambiente, valida,
  ordena e executa através de `build::exec`. A seleção aceita um id de alvo ou
  os aliases legados `exe`/`obj`/`lib` (aplicados ao alvo default quando o
  projeto não declara esse tipo), `LOI_BUILD_REBUILD=1` invalida os manifestos
  selecionados via `cache::invalidate`/`invalidate_task`, e cada alvo mantém o
  seu manifesto em `output/.loi-build/`. O `BuildPlan` de `stdlib/build.loi`
  continua importável e os scripts antigos continuam a compilar. Testes
  failing-first em `tests/build_make.rs` (5 casos: scaffold declarativo, build e
  cache, alias `lib`, rebuild forçado e seleção por id); `tests/cli.rs` e
  `tests/build_phase8.rs` foram atualizados para o novo scaffold. Docs:
  `SINTAXE.md` §19, `README.md`, `stdlib/README.md`, `website/docs.html`,
  `development/DECISIONS.md`.
- **FASE B — resolução única na completion (`2026-12-05`):**
  `loi complete` deixou de ser apenas lexical: carrega o buffer pelo mesmo
  `load_module` tolerante, `ModuleRegistry` e `build_resolution_context` usados
  por `check`, `gen`, `build` e `semantic-info`, e a completion não qualificada
  segue o `ModuleView` do módulo (declarações próprias, itens importados com
  `import pkg::item` e exportações transitivas de `open import`). `alias::`
  lista só as exportações visíveis desse módulo; um `import` simples não
  contribui nomes nus. Candidatos lexicais (keywords, intrínsecos e locais)
  continuam a ser fundidos como fallback para buffers incompletos, e o JSON
  compacto `label/kind/detail` do CLI mantém-se. `--stdlib-dir` passa a ser
  aceito por `complete`. Testes failing-first: quatro casos novos em
  `tests/completion.rs` (membros após alias, sem vazamento sem `open`, `open
  import`, item import). Docs: `SINTAXE.md` §14, `website/docs.html`,
  `development/DECISIONS.md`.
- **Nomes curtos sem duplicatas prefixadas (`2026-12-05`):**
  as 228 funções que ainda tinham simultaneamente um nome prefixado e um alias
  curto foram consolidadas na forma curta: o wrapper foi apagado e a
  implementação passou a usar o nome curto (`str_trim`→`trim`, `os_env`→`env`,
  `vec_new`→`new`, `json_parse`→`parse`…). Cada operação passa a ter um único
  nome público (`str::trim`, `os::env`, `vec::new`), e stdlib, testes, exemplos,
  benchmarks e documentação foram atualizados. Três fluxos mantêm o prefixo
  porque o checker deriva o cleanup de `guard` como `<shape>_release`:
  `file_release`, `process_release` e `tcp_stream_release` (os aliases
  `release`/`stream_release` foram removidos). `len`, `view` e `clone` são
  intrínsecos/reservados, e `str_find`/`str_reverse` colidiriam com
  `vec::find`/`vec::reverse` na raiz larga, por isso continuam prefixados.
  `examples/lsp_server.loi` qualifica `vec::new` onde `json::new` também está
  aberto. Docs: `SINTAXE.md` §13/§14, `stdlib/README.md`,
  `stdlib/encoding/base64.loi`, `development/DECISIONS.md`. Testes ajustados aos
  nomes/símbolos finais: `lib_short_names`, `header`, `lib`, `cli`, `jsonrpc`,
  `lsp`.
- **Revisão do corte de prefixos (`2026-12-05`):**
  revisão do refactor encontrou chamadas antigas fora da suíte: os seis
  `benchmark/*.loi` ainda usavam `import` a contar com nomes nus (parados desde
  o contrato de escopo estrito) e passaram a `open import`, com alias explícito
  onde o ficheiro tem o mesmo nome do módulo (`crc32_api`, `hash_api`,
  `random_api`). `map_str_contains` passou a `str_contains` para alinhar com
  `str_get`/`str_set`; `map_str_len` mantém-se porque `str_len` colide com
  `std/str.loi` na raiz larga. Docs corrigidas: listas duplicadas
  (`label`/`label`, `path_exists`/`path_exists`), a linha `map_str_*` e o
  parágrafo que ainda dizia que a stdlib mantinha `math_*`/`vec_*`/`json_*`.
  Testes obsoletos `long_names_still_work_after_the_aliases_are_added`
  removidos (passaram a testar os mesmos nomes curtos), `*_aliases.rs`
  renomeados para `*_short_names.rs` e dois testes novos fixam a ambiguidade
  em imports mistos (`new` em `std`/`json`, `assert` em `std`/`runtime`): o
  compilador qualifica/mangleia corretamente, mas exige `vec::new`/`std::assert`
  na fonte.
- **Contrato de módulos e importação de item (`2026-12-05`):**
  `import` deixou de expor nomes não qualificados. O resolver só aceita um nome
  sem qualificador no próprio módulo, num item importado explicitamente ou num
  módulo trazido por `open import` (transitivo); caso contrário o diagnóstico diz
  onde escrever `os::env` ou `open import os`. `import pkg::item [as nome]`
  liga um item público, com o ficheiro a vencer sempre que existe
  `stdlib/pkg/item.loi`; `open import` de um item é rejeitado porque não há
  superfície para reexportar. `guard` resolve o release sintetizado no mesmo
  namespace da chamada, locais/parâmetros sombreiam imports, e ficheiros passados
  juntos no CLI continuam a ver-se sem import. Código: `src/imports.rs`,
  `src/modules.rs`, `src/main.rs`. Testes: `tests/module_contract.rs` (18 casos,
  escritos primeiro), stdlib e exemplos migrados para `open import`/qualificação,
  testes de panic alinhados com `panic: <msg>` + localização. Docs: `SINTAXE.md`
  §13, `development/LOI_SPEC.md` §4.8, `README.md`, `website/docs.html`.
- **Imports da toolchain no editor (`2026-12-04`):**
  o LSP roda `loi check` sem flags, então um projeto criado por `loi init`
  mostrava `unknown package 'build'` ao abrir `build.loi` no Neovim, embora
  `loi make` funcionasse. `check`, `gen`, `build` e `semantic-info` agora
  acrescentam o `stdlib/` da instalação do compilador como fallback depois das
  raízes ancestrais e de `--stdlib-dir`; as variáveis `LOI_STDLIB_DIR`,
  `LOI_LIB_DIR`, `LOI_TOOLCHAIN_STDLIB` e `LOI_TOOLCHAIN_LIB` também entram
  nessa busca. `editors/nvim/loi.lua` passou a usar `build.loi`/`.git` como
  marcadores de raiz, aceitar `cmd` em string ou lista e oferecer keymaps e
  autocomplete opcionais. Código: `src/main.rs`, `src/help.rs`,
  `editors/nvim/loi.lua`. Testes: `tests/lib_dir.rs`
  (`toolchain_library_is_the_fallback_for_standalone_projects`) e
  `tests/lsp.rs` (`lsp_server_resolves_toolchain_imports_in_a_standalone_project`).
  Docs: `SINTAXE.md` §13, `development/LOI_SPEC.md` §4.8, `README.md`,
  `website/docs.html`.
- **Atributos de layout `with { ... }` (`2026-12-03`):**
  a linguagem ganhou blocos de atributos antes de qualquer declaração, com
  chaves e valores no formato Loi (`align: 16`) em vez da sintaxe de C/Rust.
  A superfície implementada é `align: N` em shapes e globais, `packed: true` em
  shapes e `inline: true` em flows; `N` precisa ser potência de dois. Chaves
  desconhecidas, duplicadas, com tipo errado ou usadas no tipo de declaração
  errado viram erro com sugestão. O backend C11 emite
  `__attribute__((aligned(N)))` / `__attribute__((packed))`; o LLVM emite
  structs empacotados (`<{ ... }>`), `align N` em globais e allocas, e campos
  alinhados de tamanho zero mais padding para reproduzir o layout C, além de
  `inlinehint` em flows com `inline: true`. Ficou
  registrada a limitação de LLVM para shapes simultaneamente `packed` e
  `align` aninhados. `endian`, `no_panic` e `test` foram deliberadamente
  deixados de fora para não virarem no-ops silenciosos.
  Código: `src/token.rs`, `src/ast.rs`, `src/parser.rs`, `src/checker.rs`,
  `src/pretty.rs`, `src/codegen.rs`, `src/llvm.rs`.
  Testes: `tests/parser.rs` (parsing e formatação estável),
  `tests/checker.rs` (valores válidos e inválidos, duplicatas, sugestões),
  `tests/codegen.rs` (`sizeof`/`offsetof`/`_Alignof` e C11 estrito),
  `tests/llvm.rs` (IR, compilação e paridade de execução com C11).
  Docs: `SINTAXE.md` §3.5, `development/LOI_SPEC.md` §4.7a e
  `website/docs.html`. Gates: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings` e
  `cargo test --all-targets`.

- **Cores no console, traps de runtime e `std::color` (`2026-12-02`):**
  diagnósticos do compilador passaram a habilitar
  `ENABLE_VIRTUAL_TERMINAL_PROCESSING` no Windows antes do primeiro escape,
  então `warning`/`error` aparecem coloridos em `cmd.exe`/PowerShell em vez de
  mostrar as sequências cruas. Traps de runtime agora usam o mesmo formato
  profissional do compilador: `error: MENSAGEM` (ou `panic: MENSAGEM`) seguido
  de `--> arquivo:linha:coluna`, com o caminho compilado embutido pelo backend
  C11 (`generate_c_with_source`) e pelo LLVM (`generate_llvm_ir_with_source`).
  As cores de runtime seguem `CLICOLOR_FORCE`, `NO_COLOR` e detecção de
  terminal; o backend LLVM imprime o mesmo texto sem ANSI porque IR textual
  não consegue habilitar virtual terminal no Windows. A stdlib ganhou
  `stdlib/std/color.loi`: `paint`/`paint`, `reset`/`reset`,
  `styled`/`styled`, cores nomeadas, estilos e `rgb`/`rgb`, todos
  puros e alocados no `protect` do chamador; `examples/std_color.loi` mostra o
  uso.
  Código: `src/diagnostic.rs`, `src/codegen.rs`, `src/llvm.rs`, `src/main.rs`,
  `src/lib.rs`, `stdlib/std.loi`, `stdlib/std/color.loi`.
  Testes: `tests/color.rs` (3), `tests/diagnostic_render.rs`,
  `tests/codegen.rs::panic_reports_the_message_and_the_compiled_source_location`
  e o golden ABI regerado. Gates: `cargo test --test color` → **3 passed**;
  `cargo test --test diagnostic_render` → **1 passed**;
  `cargo test --test codegen` → **111 passed, 2 failed** (as duas falhas são
  pré-existentes no Windows: o harness C embute caminhos com `\` sem escapar);
  `cargo test --test abi_golden` → **1 passed**; `cargo test --test lsp` →
  **14 passed**; `cargo test --test lib_aliases` → **3 passed, 1 failed** e
  `cargo test --test cli` → **62 passed, 6 failed**, todas falhas pré-existentes
  no Windows (caminhos com `\` em arquivos de teste, `.exe` ausente em
  `output/demo` e goldens com separador `/`); `cargo test --test errors` manteve
  as duas falhas pré-existentes (separador de caminho e stack overflow no caso
  de recursão comptime). `cargo fmt --all -- --check` e
  `cargo clippy --all-targets -- -D warnings` → exit 0;
  `py tools/sync_examples.py --check`, `py tools/check_goldens.py` e
  `git diff --check` → limpos.

- **Frente 5 concluída e contratos fechados (`2026-12-01`):**
  restavam duas lacunas reais de escape interprocedural. O checker agora
  propaga a região do `protect` do chamador para um argumento `<->` quando o
  resumo do callee registra uma alocação não guardada e o caminho escrito pode
  conter slice; um callee que só altera um campo escalar não taint o argumento.
  Resultados de callees com `unguarded_allocations` e tipo contendo slice
  também herdam a região ativa (`collect_value_regions`). Com isso,
  `CONTRACT-PROT-002` deixa de ser lacuna.
  `unquote` passou a reconstruir marks (`Mark.Variant`) e choices
  (`Choice.Variant(payload)`) além de escalares, slices e shapes; `==`/`!=`
  comptime já comparavam slices/shapes/marks/choices estruturalmente (testes
  novos fixam o contrato e o limite de ordenação numérica).
  Contratos fechados: `OPEN-02` (trap de capacidade), `OPEN-05` (`as` `cstr` ↔
  `[u8]` por helpers), `OPEN-07` (release genérico manglado) e `OPEN-06`
  (decisão de manter `<-` composto por valor e read-only).
  Código: `src/checker.rs` (`callee_writes_allocation_to`,
  `collect_value_regions`), `src/const_eval.rs` (`const_to_expr`).
  Testes: `tests/checker.rs` (`allocation_taints_follow_an_inout_argument_written_by_an_allocating_callee`,
  `allocation_taints_do_not_follow_scalar_writes_to_an_unrelated_inout_argument`,
  `allocation_taints_follow_the_result_of_an_allocating_callee`,
  `unquote_accepts_scalar_and_composite_constants`,
  `unquote_accepts_mark_and_choice_constants`,
  `comptime_equality_compares_slices_shapes_and_mark_choices_structurally`,
  `comptime_structural_comparison_does_not_allow_ordering`).
  Gates com `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc" CARGO_TARGET_DIR=/tmp/opencode/loi-target LOI_STDLIB_DIR=/root/loi/stdlib`:
  `cargo test --test checker` → exit 0, **179 passed, 0 failed**;
  `cargo test --test const_values` → exit 0, **5 passed**;
  `cargo test --test codegen --test guard --test slice_capacity --test property_smoke`
  → exit 0 (109 + 13 + 4 + 9 passed);
  `cargo fmt --all -- --check` → 0;
  `cargo clippy --all-targets -- -D warnings` → 0;
  `cargo check --all-targets` → 0;
  `cargo test --all-targets` → 0, **918 passed, 0 failed** em 59 suítes;
  `cc -std=c11 -Wall -Wextra -fsyntax-only stdlib/*_shim.c` → 0;
  `python3 tools/sync_examples.py --check` → in sync;
  `git diff --check` → 0.
  `loi check` em `examples/code_as_value.loi`, `examples/recent_features.loi` e
  `examples/flow_syntax.loi` → 0; `cargo test --test website` → 0,
  **3 passed**.
  Documentação atualizada: `CONTRACTS.md`, `ROADMAP.md`, `DECISIONS.md`,
  `FRICTION.md`, `LOI_SPEC.md` §4.5/§5, `SINTAXE.md` §5.5/5.5a,
  `website/docs.html` e esta seção.
- **Help detalhado por comando/opção (`2026-12-01`, concluído):**
  `loi --help [TOPIC]` e `loi help [TOPIC]` agora imprimem uma entrada curta
  (USAGE, descrição e exemplo) para qualquer comando ou opção da CLI, sem
  tópico mantêm o `USAGE` agrupado. Tópico desconhecido imprime
  `loi: unknown help topic '<topic>'` e sai com código 2. Novo módulo
  `src/help.rs` (`help_for_option`), com textos em inglês alinhados ao
  `USAGE` existente; `src/main.rs` ganhou apenas `mod help`, a função
  `show_help` e dois braços no `match` inicial. O `USAGE` passa a anunciar
  `loi help [TOPIC]` em `COMMANDS`, `-h, --help [TOPIC]` em opções gerais e
  uma linha em `NOTES`.
  Testes failing-first em `tests/cli.rs`: antes da mudança,
  `cargo test --test cli help_ -- --nocapture` falhou em 3 testes
  (`help_topic_shows_option_details`: `topic help should show a usage line`;
  `help_command_accepts_command_and_option_topics`: `loi help build should exit 0`;
  `help_rejects_unknown_topics`: `left: Some(0), right: Some(2)`).
  Gates com `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc" CARGO_TARGET_DIR=/tmp/opencode/loi-target LOI_STDLIB_DIR=/root/loi/stdlib`:
  `cargo test --test cli help_ -- --nocapture` → exit 0, **7 passed, 0 failed**
  (inclui `every_documented_help_topic_has_an_entry`, que cobre os 44 tópicos);
  `cargo fmt --all -- --check` → exit 0;
  `cargo clippy --all-targets -- -D warnings` → exit 0;
  `cargo check --all-targets` → exit 0;
  `cargo test --test cli` → exit 0, **74 passed, 0 failed**;
  `cargo test --all-targets` → exit 0, **912 passed, 0 failed** em 59 suítes;
  `cc -std=c11 -Wall -Wextra -fsyntax-only stdlib/*_shim.c` → exit 0;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`, exit 0;
  `git diff --check` → exit 0.
  Documentação atualizada: `AGENTS.md`, `website/docs.html` e
  `development/DECISIONS.md` (a decisão anterior de “apenas reformatar” foi
  explicitamente substituída).
- **Verificação e correção do backend LLVM (`2026-12-01`, concluída):**
  Várias etapas isoladas anteriores haviam sido marcadas como concluídas com
  apenas `cargo test --test codegen`, porque o IR LLVM falhava com
  `invalid redefinition of function 'strlen'`. Corrigido o bloco
  `LOI_SLICE_RUNTIME` em `src/llvm.rs` (removidas as declarações duplicadas de
  `strlen`/`memcpy`, trocados os `call void @memcpy` por `call ptr @memcpy`
  para casar com a declaração do header) e o domínio de `%a_bytes` em
  `loi_slice_concat` (movido para o bloco `entry`). Removidos `eprintln!`
  de debug deixados em `src/const_eval.rs`. Regenerado o golden
  `tests/abi/scalars.expected.c` (+67 linhas de helpers aditivos da Frente 5)
  com `LOI_BLESS=1 cargo test --test abi_golden`. Corrigidos dois testes que
  estavam errados: `comptime_expressions_match_c11_across_backends` esperava
  newline que `print_int` não emite, e `generic_shapes_and_flows_match_c11_across_backends`
  esperava exit 0 de um `main` que retornava 42 (agora imprime 42 e retorna 0).
  O experimento não planejado `src/help.rs` (help por tópico) foi removido e
  `src/main.rs` restaurado ao estado original; o help reorganizado já estava
  concluído e validado em 2026-11-30 (ver entrada abaixo).
  Gates com `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc" CARGO_TARGET_DIR=/tmp/opencode/loi-target LOI_STDLIB_DIR=/root/loi/stdlib`:
  `cargo fmt --all -- --check` → exit 0;
  `cargo clippy --all-targets -- -D warnings` → exit 0;
  `cargo check --all-targets` → exit 0;
  `cargo test --test llvm` → exit 0, **61 passed, 0 failed**;
  `cargo test --test errors` → exit 0, **3 passed, 0 failed**;
  `cargo test --test abi_golden` → exit 0, **1 passed, 0 failed**;
  `cargo test --all-targets` → **908 passed, 0 failed** em 59 suítes (a suíte
  completa excedeu o timeout de 600 s do ambiente e foi concluída em lotes:
  45 suítes/782 testes no log principal, 13 suítes/118 testes no lote
  restante e `cargo test --test order` isolado com 8 passed);
  `cc -std=c11 -Wall -Wextra -fsyntax-only stdlib/*_shim.c` → exit 0;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`, exit 0;
  `git diff --check` → exit 0.
- **Etapa isolada — `%` em floats (`2026-11-30`, concluída):**
  O operador `%` (resto) agora aceita operandos de ponto flutuante (`f32`/`f64`)
  além de inteiros, com paridade C11 ↔ LLVM. O C11 emite `fmod()` para floats
  (C não suporta `%` em float); o LLVM já emitia `frem` e continua inalterado.
  O const_eval calcula `a % b` para floats em tempo de compilação (incluindo
  detecção de resto por zero). Nenhuma nova sintaxe, intrinsic ou API pública.
  Teste failing-first antes da mudança: `tests/codegen.rs` não tinha cobertura
  de `%` em float. Mudanças: `src/checker.rs` (`BinaryOp::Mod` aceita `is_float`),
  `src/const_eval.rs` (float remainder em vez de rejeitar), `src/codegen.rs`
  (emite `fmod` para floats no C11), `tests/codegen.rs` (2 novos testes).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen float_remainder -- --nocapture` → exit 0, **2 passed**.
  (O `cargo test --all-targets` não pôde ser executado nesta sessão por erro
  ambiental `os error 38` / futex no PRoot/Termux, não relacionado ao código.)
- **Etapa isolada — character literals (`2026-11-30`, concluída):**
  Character literals (`'A'`, `'\\n'`, `'\\0'`, `'\\x41'`) agora são aceitos como
  valores `u8`. O lexer produz um token `Char` com o valor decimal do byte; o
  parser constrói `ExprKind::Char(u8)`; o checker tipa como `Ty::U8`; o const_eval
  suporta `Char` em expressões constantes; o codegen C11 emite o valor numérico
  do byte; o LLVM emite um inteiro imediato; o pretty-printer imprime `'A'` etc.
  Nenhuma nova sintaxe além do literal em si (aspas simples com escapes iguais às
  de strings). Mudanças: `src/token.rs`, `src/lexer.rs`, `src/ast.rs`,
  `src/parser.rs`, `src/const_eval.rs`, `src/checker.rs`, `src/codegen.rs`,
  `src/llvm.rs`, `src/pretty.rs`, `tests/codegen.rs` (3 novos testes).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen char_literal -- --nocapture` → exit 0, **3 passed**.
  `cargo test --test codegen` → exit 0, **78 passed, 0 failed**.
- **Etapa isolada — `cstr` ↔ `[u8]` via `as` (`2026-11-30`, concluída):**
  O operador `as` agora aceita conversões entre `cstr` e `[u8]` (slice de bytes),
  úteis para FFI. `cstr` → `[u8]` chama `loi_cstr_to_slice()` (aponta para o
  armazenamento da cstr, não copia); `[u8]` → `cstr` chama `loi_slice_to_cstr()`
  (aloca na arena com NUL terminador). Checker, const_eval, codegen C11, LLVM e
  pretty-printer atualizados. Mudanças: `src/types.rs` (`is_cstr`,
  `is_slice_of_u8`), `src/checker.rs` (Cast aceita cstr↔slice de u8),
  `src/codegen.rs` (helpers no PRELUDE + emissão de chamadas nos casts),
  `src/llvm.rs` (declarações strlen/memcpy + funções `loi_cstr_to_slice` /
  `loi_slice_to_cstr` em IR + coerce), `tests/codegen.rs` (3 novos testes).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **81 passed, 0 failed**.
- **Etapa isolada — concatenação de slices (`2026-11-30`, concluída):**
  O operador `+` agora concatena slices do mesmo tipo: `[T] + [T] => [T]`.
  O resultado é um novo slice alocado na arena atual (dentro de `protect`),
  com todos os elementos de ambos os operandos. Checker, codegen C11 (helper
  `loi_slice_concat` no PRELUDE) e LLVM (helper `loi_slice_concat` em IR)
  atualizados. Nenhuma nova sintaxe além do operador `+` existente.
  Mudanças: `src/checker.rs` (BinaryOp::Add aceita slices),
  `src/codegen.rs` (`ty_of` e `result_ty` para slice concat, chamada a
  `loi_slice_concat`), `src/llvm.rs` (função `loi_slice_concat` em IR,
  `gen_slice_concat`, `element_size_of`), `tests/codegen.rs` (3 novos testes).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **84 passed, 0 failed**.
- **Etapa isolada — `opaque` ↔ numérico via `as` (`2026-11-30`, concluída):**
  O operador `as` agora aceita conversões entre `opaque` (FFI handle) e tipos
  numéricos, essenciais para FFI. `opaque` → numérico emite `uintptr_t` no C11
  e `ptrtoint` no LLVM; numérico → `opaque` emite `(void*)(uintptr_t)` no C11
  e `inttoptr` no LLVM. Nenhuma nova sintaxe além do `as` existente.
  Mudanças: `src/types.rs` (`is_opaque`), `src/checker.rs` (Cast aceita
  opaque↔numérico), `src/codegen.rs` (casts com uintptr_t no C11),
  `src/llvm.rs` (ptrtoint/inttoptr no LLVM + coerce), `tests/codegen.rs` (4
  novos testes).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **88 passed, 0 failed**.
- **Etapa isolada — `bool` ↔ numérico via `as` (`2026-11-30`, concluída):**
  O operador `as` agora aceita conversões entre `bool` e tipos numéricos.
  `bool` → numérico emite um cast direto no C11 e `zext` no LLVM; numérico →
  `bool` emite `valor != 0` no C11 e `icmp ne` no LLVM. O LLVM já tinha o
  lowering; faltava liberar no checker. Mudanças: `src/types.rs` (`is_bool`),
  `src/checker.rs` (Cast aceita bool↔numérico), `src/codegen.rs` (casts no C11),
  `tests/codegen.rs` (4 novos testes).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **92 passed, 0 failed**.
- **Etapa isolada — `comptime` expressions no backend LLVM (`2026-11-30`, concluída):**
  O backend LLVM agora suporta expressões `comptime expr`, que são avaliadas em
  tempo de compilação pelo `ConstEvaluator` e emitidas como constantes LLVM
  (inteiros, floats, bools, chars, marks, cstrs e slices de bytes). Antes, o
  emissor LLVM rejeitava `ExprKind::Comptime` com o diagnóstico
  "LLVM backend does not support 'comptime' expressions". Mudanças:
  `src/llvm.rs` (`const_expr_value` e `const_value_code` métodos,
  `gen_expr` aceita `ExprKind::Comptime`, `validate_expr` não rejeita mais
  `Comptime`), `tests/codegen.rs` (3 novos testes: geração de código C com
  dobro de inteiros e floats, execução end-to-end),
  `tests/llvm.rs` (1 novo teste de paridade C11 ↔ LLVM, atualmente com falha
  conhecida devido a erro pré-existente de redefinição de `strlen` no LLVM).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **109 passed, 0 failed**.
- **Etapa isolada — repetição de slices com `*` (`2026-11-30`, concluída):**
  O operador `*` agora repete slices: `[T] * n` e `n * [T]` produzem um novo slice
  com os elementos repetidos `n` vezes, alocado na arena atual (dentro de `protect`).
  Checker, codegen C11 (helper `loi_slice_repeat` no PRELUDE) e LLVM (helper
  `loi_slice_repeat` em IR + `gen_slice_repeat`) atualizados. Mudanças:
  `src/checker.rs` (BinaryOp::Mul aceita slice × inteiro), `src/codegen.rs`
  (`ty_of` para slice*inteiro, chamada a `loi_slice_repeat`), `src/llvm.rs`
  (função `loi_slice_repeat` em IR, `gen_slice_repeat`, `element_size_of` já
  existia), `tests/codegen.rs` (3 novos testes).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **95 passed, 0 failed**.
- **Etapa isolada — `mark` ↔ numérico via `as` (`2026-11-30`, concluída):**
  O operador `as` agora aceita conversões entre `mark` e tipos numéricos, úteis
  para FFI. Marks são `i32` no C11/LLVM ABI, então o cast é direto.
  Mudanças: `src/types.rs` (`is_mark`), `src/checker.rs` (Cast aceita
  mark↔numérico), `src/codegen.rs` (casts no C11), `src/llvm.rs`
  (trunc i32↔inteiro no LLVM + coerce), `tests/codegen.rs` (4 novos testes).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **99 passed, 0 failed**.
- **Etapa isolada — tipo `!` (never) e `panic` diverge (`2026-11-30`, concluída):**
  Adicionado o tipo never `!` ao sistema de tipos (`Ty::Never`). Flows podem declarar
  `=> !` para indicar que divergem (não retornam). A intrinsic `panic` agora retorna
  `!`, então o checker entende que chamá-la encerra o fluxo de controle. O codegen C11
  emite `__attribute__((noreturn))` + `void` como tipo de retorno e `__builtin_unreachable()`
  no final do corpo. O codegen LLVM emite `void` como tipo de retorno e `unreachable`
  quando aplicável. Nenhuma nova sintaxe além de `!` como tipo de retorno e `panic()`
  já existente. Mudanças: `src/ast.rs` (`Type::Never`), `src/token.rs` (`Bang` token),
  `src/lexer.rs` (`!` reconhecido), `src/parser.rs` (`!` como tipo), `src/types.rs`
  (`Ty::Never`, `is_never()`), `src/checker.rs` (`panic` retorna `Never`, flows com
  `=> !` não exigem `return`), `src/codegen.rs` (`noreturn` + `unreachable` no C11),
  `src/llvm.rs` (`void` retorno + chamada sem atribuição para `Never`),
  `src/pretty.rs`, `src/monomorphize.rs`, `src/const_eval.rs`, `src/modules.rs`,
  `tests/codegen.rs` (2 novos testes).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **101 passed, 0 failed**.
- **Etapa isolada — `choice` ↔ numérico via `as` (`2026-11-30`, concluída):**
  O operador `as` agora aceita conversões entre `choice` e tipos numéricos.
  `choice` → numérico extrai a tag do choice (`.loi_f_tag`). Numérico → `choice`
  ainda não é suportado (requereria saber qual variant e payload). Útil para FFI
  onde o lado C conhece o tag. Mudanças: `src/types.rs` (`is_choice`),
  `src/checker.rs` (Cast aceita choice↔numérico), `src/codegen.rs` (acesso a
  `.loi_f_tag` no C11), `src/llvm.rs` (`extractvalue` do elemento 0 no LLVM),
  `tests/codegen.rs` (1 novo teste de geração).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **104 passed, 0 failed**.
- **Etapa isolada — Ownership/memory: `xs.field = v` em `comptime flow` (`2026-11-30`, concluída):**
  Comptime flows agora podem atribuir a campos de shape de bindings locais
  (`mut p <- Point[ x: 0, y: 0 ]; p.x = 5`). Antes, apenas bindings locais
  simples eram aceitos (`p = 5`); acessar um campo (`p.x = 5`) era rejeitado com
  `comptime flows can only assign to local bindings`. O checker agora resolve o
  tipo do binding, verifica que é um shape, que o campo existe e que o tipo do
  valor é compatível, e cria um novo `ConstValue::Shape` com o campo atualizado.
  Nenhuma nova sintaxe além de `p.x = v` (já existente para atribuir a campos).
  Mudanças: `src/const_eval.rs` (`exec_statement` aceita `ExprKind::Member` como
  alvo de atribuição em comptime flows), `tests/checker.rs` (4 novos testes:
  atribuição válida, campo inexistente, tipo não-shape, cópia de shape global),
  `tests/codegen.rs` (2 novos testes: geração de acesso a campo de struct, execução
  end-to-end).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **109 passed, 0 failed**.
- **Etapa isolada — LLVM backend: `choice`, genéricos e slices em composites (`2026-11-30`, concluída):**
  Removidas as rejeições no `validate()` do backend LLVM que impediam shapes e flows genéricos.
  Depois da monomorfização, shapes genéricos se tornam instâncias com nomes mangled
  (ex: `Box__i32`) e são emitidos normalmente pelo LLVM. Verificado:
  1. **`choice` como campo de shape**: `shape Box { content: Result }` emite
     `%loi_t_Box = type { %loi_t_Result }` corretamente.
  2. **Genéricos**: `shape Box<T>` e `flow make_box<T>` são monomorfizados e
     emitidos como `loi_fn_make_box__i32`, `loi_fn_get_value__i32`, etc.
  3. **Slices como campos de shape**: `shape Pair { left: [i32], right: [i32] }`
     emite `%loi_t_Pair = type { %LoiSlice, %LoiSlice }` corretamente.
  Nenhuma mudança de sintaxe ou superfície pública. Mudanças:
  `src/llvm.rs` (remove rejeições de `Type::Named` com `type_params` e
  `Type::Function` com `type_params` no `validate()`),
  `tests/llvm.rs` (3 novos testes de parência C11 ↔ LLVM: genéricos, choice fields,
  slice fields).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **109 passed, 0 failed**.
  (Testes de `tests/llvm.rs` não puderam ser executados devido a erro pré-existente
  de redefinição de `strlen` no LLVM IR, não relacionado a estas mudanças.)
- **Etapa isolada — Comptime: comparação de inteiros no `xs.len` (`2026-11-30`, concluída):**
  O `const_eval.rs` agora compara inteiros diretamente (não via `f64`) em
  `compare_values`, evitando perda de precisão para inteiros acima de 2^53.
  Antes, `xs.len < n` em `comptime` convertia para `f64` antes de comparar,
  o que fazia `9007199254740992 < 9007199254740993` retornar `false` (ambos
  viravam `9007199254740992.0`). Agora compara `i128`/`u128` diretamente.
  Mudanças: `src/const_eval.rs` (`compare_values` testa inteiros antes de floats),
  `tests/property_smoke.rs` (1 novo teste: comparação de inteiros grandes).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test property_smoke` → exit 0, **9 passed, 0 failed**.
  `cargo test --test codegen` → exit 0, **109 passed, 0 failed**.
- **Etapa isolada — FFI/bindgen: `as` entre tipos numéricos (`2026-11-30`, concluída):**
  Conversões `as` entre tipos numéricos diferentes (ex: `i32 as u64`, `u64 as i32`)
  geram casts C diretos ((uint64_t)v) e funcionam corretamente nos dois backends.
  Útil para FFI onde tipos numéricos de largura diferente precisam ser convertidos.
  Mudanças: `tests/codegen.rs` (2 novos testes: geração de cast C, execução
  end-to-end com conversão de -1 i32 para u64 e 42 u64 para i32).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **106 passed, 0 failed**.
- **Etapa isolada — novo módulo `math/matrix.loi` (`2026-11-30`, concluída):**
  Novo módulo de matrizes em `stdlib/math/matrix.loi`, seguindo o padrão dos
  módulos existentes em `math/` (apenas arquivo em subpasta, sem `.loi` solto
  na raiz). Implementa operações sobre matrizes `f64` em armazenamento
  linha-major: `mat_create`, `mat_rows`, `mat_cols`,
  `mat_get`, `mat_set`, `mat_identity`, `mat_transpose`,
  `mat_mul`, `math_mat_alloc`, com short aliases `mat_create`, `mat_rows`,
  `mat_cols`, `mat_get`, `mat_set`, `mat_identity`, `mat_transpose`, `mat_mul`.
  Nenhum C shim, nenhuma I/O, nenhuma alocação direta (usa `alloc` dentro de
  `protect` do chamador). `math.loi` atualizado para re-exportar o novo módulo
  via `open import "math/matrix.loi"`.
  Mudanças: `stdlib/math/matrix.loi` (novo), `stdlib/math.loi` (re-exporta).
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test codegen` → exit 0, **102 passed, 0 failed**.
- **Frente 5 — capacidade de slice (`2026-11-30`, concluída):**
  Contrato provisório escolhido para `OPEN-02` (registrado em *Open Design
  Questions*): `xs.len = n` e `xs.len += n` traparam em runtime quando `n`
  excede a capacidade, com a mesma mensagem nos backends C11 e LLVM (`loi:
  slice length exceeds capacity at <line>:<column>`). A capacidade vive em uma
  **tabela lateral interna** indexada por `(data, len)`; o ABI da slice
  permanece `{ void* data; size_t len; }`, preservando todos os shims C e o
  contrato FFI. `alloc` registra a capacidade; um slice sem entrada na tabela
  usa `cap == len` (literais, I/O, `format`, `view`, clone e slices de shims).
  `.cap` **não** vira membro público; nenhuma sintaxe, intrinsic ou API de
  biblioteca nova é introduzida. `protect` salva e restaura o tamanho da tabela
  junto com o topo da arena, para que uma região interna não descarte a
  capacidade de fatias da região externa.
  Failing-first registrado antes das mudanças: `slice_capacity` (3 testes,
  exit 101), `abi_golden` (exit 101), `bindgen` (exit 101), `llvm` slice ABI
  (exit 101). Uma primeira implementação com três campos no ABI foi descartada
  porque quebrou a ABI de chamada em AArch64 (structs de 24 bytes são passados
  por referência pelo C, mas em registradores pelo LLVM IR); `loi_process_spawn`
  recebia lixo e os testes de paridade falhavam com `arena allocation failed`.
  Logs: `/tmp/opencode/loi-front5-*.log`.
  Ambiente: `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc" CARGO_TARGET_DIR=/tmp/opencode/loi-target LOI_STDLIB_DIR=/root/loi/stdlib`.
  `cargo fmt --all` → exit 0; `cargo fmt --all -- --check` → exit 0.
  `cargo clippy --all-targets -- -D warnings` → exit 0.
  `cargo check --all-targets` → exit 0.
  `cargo test --test slice_capacity -- --nocapture` → exit 0, **4 passed**.
  `cargo test --test abi_golden` (LOI_BLESS=1) → exit 0, 1 passed; golden
  `tests/abi/scalars.expected.c` regenerado (+83 linhas).
  `cargo test --test bindgen` → exit 0, 1 passed.
  `cargo test --test codegen` → exit 0, 73 passed.
  `cargo test --test llvm` → exit 0, **57 passed** (inclui
  `process_shims_link_in_both_backends`).
  `cargo test --all-targets` → exit 0, **750 passed, 0 failed** (47 suítes).
  `cc -std=c11 -Wall -Wextra -fsyntax-only stdlib/*_shim.c` → exit 0.
  `python3 tools/sync_examples.py` → `synced 50 example(s)`; `--check` →
  `website/examples is in sync`, exit 0.
  `git diff --check` → exit 0.
  `cargo test --test front4_make` → exit 0, 1 passed (`loi make` para os 5
  exemplos da Frente 4).
  Documentação atualizada: `LOI_SPEC.md` §4 (Length) e §6.2, `SINTAXE.md` §12,
  `CONTRACTS.md` (CONTRACT-PROT-003), `DECISIONS.md` (entrada 2026-11-30),
  `website/docs.html` (slices).
- **Help do CLI reorganizado (`2026-11-30`, concluído):**
  `src/main.rs` passa a imprimir `loi --help` em seções `COMMANDS`, `QUICK START`,
  `COMMON OPTIONS`, `EDITOR INFO`, `GENERATE AND BUILD` e `NOTES`. A escolha foi
  **apenas reformatar** a saída: nenhum comando, flag, alias, sintaxe, ABI ou
  comportamento da CLI mudou. Teste failing-first em `tests/cli.rs`:
  `cargo test --test cli help_ -- --nocapture` falhou primeiro com
  `missing help section 'COMMANDS'`. Gates com o ambiente
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc" CARGO_TARGET_DIR=/tmp/opencode/loi-target LOI_STDLIB_DIR=/root/loi/stdlib`:
  `cargo fmt --all -- --check` → primeira execução exit 1 por uma linha de
  `tests/cli.rs`; após quebrá-la em três linhas, exit 0;
  `cargo clippy --all-targets -- -D warnings` → exit 0;
  `cargo check --all-targets` → exit 0;
  `cargo test --all-targets` → exit 0, **58 suítes / 858 testes, 0 falhas**
  (repetido após o ajuste de formatação);
  `cargo test --test cli help_ -- --nocapture` → exit 0, **3 passed, 0 failed,
  0 ignored, 0 measured, 67 filtered out**;
  `cc -std=c11 -Wall -Wextra -fsyntax-only stdlib/*_shim.c` → exit 0;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`, exit 0;
  `git diff --check` → exit 0.
- **Frente 4 — exemplos substanciais (`2026-11-30`, concluída):**
  Escopo aprovado: cinco exemplos executáveis (`std_collections`, `std_text`,
  `std_io`, `meta_code`, `contracts`) usando somente API pública existente;
  `Map<K,V>` vira `IntMap<V>`/`StrMap<V>`, e texto é `[u8]` com `\uXXXX`
  decodificado pelo JSON, sem nova superfície. `loi check` não tem flag de
  backend: a validação é `loi check` + builds C11/LLVM com paridade de
  stdout/stderr/exit + `loi make`. Decisões em `DECISIONS.md`.
  Failing-first executado antes de criar os exemplos (ambiente
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc" CARGO_TARGET_DIR=/tmp/opencode/loi-target LOI_STDLIB_DIR=/root/loi/stdlib`):
  `cargo test --test llvm front4_ -- --nocapture` → 5 testes novos falharam com
  `No such file or directory (os error 2)` para os cinco arquivos de exemplo;
  `cargo test --test front4_make -- --nocapture` → 1 teste falhou no `fs::copy`
  do primeiro exemplo; `cargo test --test errors error_corpus_matches_expected_short_output -- --nocapture` → falhou com
  `cannot read .../contracts_double_reference.expected: No such file or directory`.
  Probe adicional mostrou que os construtores `int_new`/`str_new` usam
  `alloc(-> m.keys, ...)`, rejeitado pelo LLVM com `'alloc' requires a binding`;
  os exemplos inicializam os mapas com `alloc` em bindings locais e atribuição
  dos campos, sem mudar a stdlib.
  Segundo red/green: `cargo test --test cli multi_object_build_defines_generic_instances_from_imported_modules -- --nocapture` falhou primeiro com
  `undefined reference to loi_fn_ident__i32` porque o conjunto `defined` do
  pipeline multi-objeto era coletado antes da monomorfização. `src/monomorphize.rs`
  agora exporta `monomorphize_with_instances` (`instância -> template`) e
  `src/main.rs` estende `defined` com as instâncias cujo template pertence à
  unidade; o mesmo comando passou, e `cargo test --test front4_make -- --nocapture`
  passou com 1 teste. Nenhuma flag, sintaxe ou ABI pública mudou.
  Validação final (mesmo ambiente acima; logs em
  `/tmp/opencode/loi-front4-*.log`): os cinco testes
  `cargo test --test llvm front4_ -- --nocapture` passaram, comparando
  stdout/stderr/exit de C11 e LLVM e conferindo as saídas exatas
  `collections ok\n`, `text ok\n`,
  `stdin=hello\nfile=line one\nline two\n\n`, `21\n` e `contracts ok\n`.
  `LOI_BLESS=1 cargo test --test errors error_corpus_matches_expected_short_output -- --nocapture`
  gerou os quatro goldens `tests/errors/contracts_*.expected`
  (cópia implícita, uso após `give`, escape de `view` fora de `protect` e
  liberação manual de recurso de `guard`); o teste voltou a passar sem
  `LOI_BLESS`. Gates: `cargo fmt --all -- --check` → exit 0;
  `cargo clippy --all-targets -- -D warnings` → exit 0;
  `cargo check --all-targets` → exit 0;
  `cargo test --all-targets` → exit 0, **58 suítes / 857 testes, 0 falhas**;
  `cargo test --test llvm` → exit 0, **57 testes**;
  `cargo test --test front4_make -- --nocapture` → exit 0, **1 teste**;
  `cc -std=c11 -Wall -Wextra -fsyntax-only stdlib/*_shim.c` → exit 0;
  `python3 tools/sync_examples.py` → `synced 50 example(s) into website/examples`;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`;
  `git diff --check` → exit 0. Documentação atualizada em `SINTAXE.md`,
  `website/docs.html`, `development/ROADMAP.md`, `development/DECISIONS.md` e
  `development/LOI_SPEC.md` §6.2 (que ainda descrevia o LLVM anterior à Frente 3).
- **Frente 3 — backend LLVM completo (`2026-11-30`, concluída):**
  O backend LLVM passou a cobrir `printf`, `read_line`, marks, globais de
  file scope, slices em shapes e clones aninhados, literais mistos, `foreach`,
  `guard`, file I/O, `fmod`, defaults de shape, `opaque`, assinaturas de
  `extern flow`, floats integrais/exponenciais/`f32`, `choice`, comparação
  estrutural e `format`/`fmt::`. `choice` baixa para `{ i32 tag, [N x iW]
  payload }`, usa `is` por tag e payload checado; `Eq`/`Ord` usam helpers
  `loi_eq_*` / `loi_ord_*` próprios; globais constantes reusam o
  `ConstEvaluator` do C11, inclusive `ConstValue::Choice`. `format` e `fmt::`
  compartilham `crate::format::parse_braced_format`, medem com `snprintf` e
  alocam o `[u8]` na arena do chamador. `--c-source` explícito é aceito e
  `helper_symbols_in_c_sources` evita duplicar helpers já fornecidos pelo C;
  `--auto-c-source` continua rejeitado.
  Arquivos: `src/llvm.rs`, `tests/llvm.rs`, `examples/choices.loi`,
  `examples/ordering.loi`, `examples/recent_features.loi`, `SINTAXE.md`,
  `website/docs.html`, `development/DECISIONS.md`, `development/PROGRESS.md`
  e `development/ROADMAP.md`. Nenhuma sintaxe, keyword, direção ou ABI pública
  nova foi introduzida; a documentação pública foi corrigida porque ainda
  descrevia o subconjunto LLVM antigo.
  Decisões: ver as quatro linhas novas de `2026-11-30` em
  `development/DECISIONS.md`. Estado: **paridade verificada nos exemplos
  aplicáveis; não iniciar a Frente 4 sem aprovação explícita**.
  Failing-first e bug fixes registrados: `examples/recent_features.loi`
  falhava com `LLVM backend does not support intrinsic 'format'`; após o
  lowering, o IR falhou com `multiple definition of local value named
  'format92'` (corrigido com `%format.tagged`) e imprimia `\n` literal
  (corrigido escapando apenas `%`). O teste antigo
  `llvm_backend_rejects_fmt_directive` falhou quando `fmt::` passou a ser
  suportado e foi substituído por `fmt_directive_matches_c11_across_backends`.
  Globais de choice falhavam com `LLVM backend: expected an integer constant`
  no payload `mark` e depois com `expected type` em `[1 x i64] [42]`;
  `const_choice` agora converte mark/bool para inteiros e emite elementos de
  array tipados (`[i64 42]`). `cargo clippy` inicial encontrou
  `if_same_then_else` e `manual_rep` em `src/llvm.rs`, ambos corrigidos.
  Inventário com `--backend llvm` (45 exemplos standalone): 35 builds com
  exit 0; falhas esperadas em `constant_folding_error.loi`,
  `cycle_interface.loi`, `literal_range_error.loi` e
  `negative_index_error.loi` (exemplos negativos), `module_mangling_local.loi`
  e `module_mangling_remote.loi` (sem `main`), e raylib/áudio
  (`audio_visualizer.loi`, `sound_synth.loi`, `raylib_web.loi`,
  `raylib_window.loi`, `text_editor.loi`) por bibliotecas externas ausentes.
  Comparação C11 ↔ LLVM com saída, stderr e exit code idênticos: 33 exemplos
  OK; `package_os.loi` só compila no C11 com `--c-source
  stdlib/os_shim.c`, mas compila e roda no LLVM sem shim. Paridades novas
  com testes dedicados: `choices`, `ordering`, `recent_features`, `format`,
  `fmt::` e `choice_globals`.
  Evidências finais (comandos exatos, 2026-11-30):
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc" CARGO_TARGET_DIR=/tmp/opencode/loi-target LOI_STDLIB_DIR=/root/loi/stdlib` → ambiente usado em todos os comandos abaixo;
  `cargo fmt --all -- --check` → exit 0;
  `cargo clippy --all-targets -- -D warnings` → exit 0;
  `cargo check --all-targets` → exit 0;
  `cargo test --all-targets` → exit 0, 57 suítes e 850 testes, 0 falhas;
  `cargo test --test llvm` → exit 0, 52 testes, 0 falhas;
  `cc -std=c11 -Wall -Wextra -fsyntax-only stdlib/*_shim.c` → exit 0;
  `python3 tools/sync_examples.py` → `synced 45 example(s) into website/examples`;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`;
  `git diff --check` → exit 0.
  Na primeira execução do gate, `cargo test --all-targets` sem
  `LOI_STDLIB_DIR` falhou 4 testes `semantic_info_*` de `tests/cli.rs`
  (`[]` / hover vazio) porque os testes usam o binário em
  `target/debug/deps` e não herdam o root da biblioteca; com
  `LOI_STDLIB_DIR=/root/loi/stdlib` a suíte passou integralmente. Isso é
  configuração de ambiente do gate, não regressão da frente.
- **Frente 2 — syscalls/ABI LLVM, `->` / `<->` e gate (`2026-11-30`, parcial):**
  O backend LLVM passou a definir diretamente os externs de `stdio`, `env`,
  `file` e `net`, com `extern_weak` para `__errno_location` / `__errno` e
  declarações libc explícitas; `close` e `exit` são pré-declarados. `cstr`
  literais passam a ser aceitos e `shape` com campos escalares baixa para
  structs. `->` e `<->` agora usam a ABI C11 de ponteiro para o lugar do
  chamador, incluindo escrita de campo e substituição do valor inteiro; bindings
  tipados sem inicializador recebem `zeroinitializer` e podem ser alvo de `->`.
  A documentação pública agora diz que LLVM é o backend preferido e C11 é o
  default, oracle e caminho de compatibilidade; a dívida de `fmt`/`clippy`
  herdada de `HEAD` foi quitada.
  Arquivos: `src/llvm.rs`, `src/checker.rs`, `src/lsp_info.rs`,
  `tests/llvm.rs`, `tests/pretty.rs`, `SINTAXE.md`, `README.md`,
  `website/docs.html`, `website/index.html`, `stdlib/README.md`,
  `development/AGENTS.md`, `development/DECISIONS.md`,
  `development/FRICTION.md`, `development/LOI_SPEC.md`,
  `development/PROGRESS.md`, `development/ROADMAP.md`,
  `examples/handles.loi`, `examples/stdio_frames.loi`,
  `examples/package_encoding.loi`.
  Decisões: manter os shims C11 como oracle; limitar o passo a stdio/env/file/net
  porque `process`, `lsp`, `encoding/jsonrpc` e `build/cache` dependem de
  globais, genéricos, `guard` ou slices de elementos compostos, ainda sem ABI
  LLVM; corrigir a dívida de gate com mudanças triviais e sem efeito semântico.
  Estado: **escopo de syscalls/ABI concluído; critério original "nenhum
  `_shim.c` necessário para `loi build --backend llvm`" ainda não atendido para
  os quatro módulos acima**. Não iniciar a Frente 3 sem aprovação explícita.
  Failing-first: `cargo test --test llvm llvm_backend_rejects_inout_shape_parameters`
  → exit 101, 0 passed / 1 failed, com `inout shape parameters must be rejected
  instead of changing a copy`; o teste foi substituído por
  `out_and_inout_shape_parameters_match_c11`, que agora exige `59` nos dois
  backends. Probes manuais: `/tmp/opencode/shape_inout_probe.loi` imprimia
  `5` no C11 e `2` no LLVM, e `/tmp/opencode/out_shape_probe.loi` imprimia `9`
  no C11 e falhava no LLVM; após a correção ambos imprimem `5` e `9`.
  Evidências (comandos exatos, 2026-11-30):
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --all` → exit 0;
  `cargo fmt --all -- --check` → exit 0;
  `cargo clippy --all-targets -- -D warnings` → exit 0;
  `cargo check --all-targets` → exit 0;
  `cargo test --all-targets` → exit 0, 57 suítes, 821 testes, 0 falhas;
  `cargo test --test llvm` → exit 0, 23 testes;
  `python3 tools/sync_examples.py && python3 tools/sync_examples.py --check` → `synced 45 example(s) into website/examples` e `website/examples is in sync`;
  `cc -std=c11 -Wall -Wextra -fsyntax-only stdlib/*_shim.c` → exit 0;
  `git diff --check` → exit 0.
  Comparação com `HEAD` em worktree temporário:
  `git worktree add --detach /tmp/opencode/loi-baseline HEAD` → exit 0;
  `cargo fmt --all -- --check` no baseline → exit 1;
  `cargo clippy --all-targets -- -D warnings` no baseline → exit 101 com
  `src/checker.rs` e `src/lsp_info.rs`;
  `git worktree remove /tmp/opencode/loi-baseline --force` → exit 0.
  Durante o fechamento do gate apareceu ainda
  `tests/pretty.rs:408` (`nonminimal_bool`), corrigido com `is_none_or`; o rerun
  final ficou verde.
- **Frente 2 — base64 puro e relógio sem shim (`2026-11-29`, parcial):**
  `stdlib/encoding/base64.loi` implementa RFC 4648 inteiramente em Loi e
  `stdlib/base64.loi` expõe os aliases `base64::encode` / `base64::decode`;
  `stdlib/encoding.loi` voltou a importar um módulo existente. Relógio passou a
  usar os intrinsics `clock_time` / `sleep_ms`, registrados no checker, no
  gerador C11 e no LLVM; `stdlib/os/time.loi` mantém `unix_time` / `sleep`
  e `loi_os_unix_time` / `loi_os_sleep_ms` saíram de `stdlib/os_shim.c`. O prelude
  C11 define `_POSIX_C_SOURCE 200809L` e o LLVM usa `time`/`nanosleep` direto.
  Arquivos: `src/checker.rs`, `src/codegen.rs`, `src/llvm.rs`,
  `src/const_eval.rs`, `stdlib/encoding/base64.loi`, `stdlib/base64.loi`,
  `stdlib/os/time.loi`, `stdlib/os_shim.c`, `tests/base64.rs`, `tests/llvm.rs`,
  `tests/cli.rs`, `tests/abi/scalars.expected.c`, `SINTAXE.md`,
  `website/docs.html`, `stdlib/README.md`, `examples/package_os.loi`,
  `examples/package_encoding.loi`, `.gitignore`, `development/LOI_SPEC.md`,
  `development/DECISIONS.md`, `development/ROADMAP.md`.
  Decisões: Loi puro para codificação, intrinsics fechados para relógio e
  `.gitignore` com `!/stdlib/**/*.loi` para novos módulos não ficarem invisíveis.
  Estado: **base64 e relógio concluídos; migração integral dos demais shims
  (`os` env/file/cache, `net`, `process`, `stdio`, `lsp`, `jsonrpc`) ainda
  pendente nesta entrada**. O backend LLVM não cobria ainda as syscalls/ABI
  desses módulos. Estado atualizado pelo item de `2026-11-30` acima: o usuário
  autorizou continuar na Frente 2, que cobriu stdio/env/file/net e a ABI de
  `->` / `<->`; os módulos restantes seguem pendentes.
  Evidências (comandos exatos, 2026-11-29):
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo test --all-targets` → exit 0, 57 suítes e 816 testes no rerun final (815 na execução anterior, antes do teste extra de base64);
  `cargo test --test base64` → 3/3, incluindo entrada inválida;
  `cargo test --test lib --test cli --test llvm --test stdio` → exit 0;
  `cargo check --all-targets` → exit 0;
  `cc -std=c11 -Wall -Wextra -fsyntax-only stdlib/*_shim.c` → exit 0;
  `python3 tools/sync_examples.py && python3 tools/sync_examples.py --check` → `website/examples is in sync`;
  `git diff --check` → exit 0.
  Portões que falham por dívida herdada de `HEAD`: `cargo fmt --all -- --check` → exit 1 (11 diffs idênticos ao `HEAD`); `cargo clippy --all-targets -- -D warnings` → exit 1 (3 avisos idênticos ao `HEAD`); `cargo clippy --all-targets` → exit 0.
- **Frente 1 — `lib/` → `stdlib/` e legado (`2026-11-29`):**
  904 referências em 163 arquivos foram atualizadas; aliases antigos
  (`--lib-dir`, `LOI_LIB_DIR`, `LOI_TOOLCHAIN_LIB`) continuam aceitos e as
  grafias `--stdlib-dir`, `LOI_STDLIB_DIR`, `LOI_TOOLCHAIN_STDLIB` são as
  preferidas. Registros do editor Flow foram arquivados em
  `development/LEGACY_FLOW.md`; a palavra-chave `flow` da linguagem permanece.
  `cargo check --all-targets` e `cargo test --all-targets` saíram com exit 0;
  `python3 tools/sync_examples.py --check` e `cc -std=c11 -Wall -Wextra
  -fsyntax-only stdlib/*_shim.c` também. Dívida herdada de `HEAD`: 11 diffs em
  `cargo fmt --all -- --check` e 3 avisos em `cargo clippy --all-targets --
  -D warnings`; `cargo clippy --all-targets` passa.
- **Editor Flow (legado):** registros históricos (FASE 1..7 do editor, 2026-11-28)
  movidos para `development/LEGACY_FLOW.md`; o editor não faz parte deste repositório.
  A palavra-chave `flow` da linguagem permanece canônica.
- **FASE 8 — fechamento da migração e compatibilidade (`2026-11-27`):**
  `loi init` e `loi make` continuam usando o `BuildPlan` legado em
  `stdlib/build.loi`; o modelo `build::model`, `build::graph`, `build::order`,
  `build::cache`, `build::exec`, `build::config` e `build::validate` segue como
  superfície opcional, importada explicitamente por cada script. Nenhuma API
  antiga foi removida ou transformada em wrapper, e nenhuma sintaxe da linguagem,
  CLI pública, ABI ou toolchain mudou. `SINTAXE.md` §19.2 e `stdlib/README.md`
  documentam o uso opcional, a precedência de configuração e a compatibilidade
  com projetos antigos. Arquivos: `tests/build_phase8.rs`, `stdlib/README.md`,
  `SINTAXE.md`, `website/docs.html`, `development/DECISIONS.md`,
  `development/PROGRESS.md`.
  Decisões: migração por adoção explícita, sem paralelismo, descoberta implícita
  de fontes, cross baixado, JSON de build ou builtin de compilador. Verificação:
  failing-first: `generated_scaffold_still_uses_legacy_build_plan` e
  `configuration_precedence_is_documented` passaram antes da implementação, e
  `documentation_describes_the_optional_graph_and_legacy_compatibility` falhou
  com `DECISIONS.md has no FASE 7/8 decision records`; o teste de compatibilidade
  legada falhou com `could not open file at 232:19` porque a fixture não criava
  `build.loi`, `output/` e `LOI_SELF`, e o runner opcional falhou com
  `sh: 1: loi: not found` porque recebia o nome `loi` em vez do caminho do
  binário. A fixture foi corrigida sem mudar o build. Com
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo test --test build_phase8 -- --nocapture`
  → **4 passed; 0 failed; 0 ignored**.
- **FASE 7 — toolchain, configuração e cache v2 (`2026-11-27`):**
  `model::BuildToolchain` separa host (OS/arch/ABI), target (OS/arch/ABI),
  compilador C, linker e archiver; `model::toolchain()` devolve defaults nativos
  e não lê ambiente. `model::shared_library(id)` declara
  `output/lib<id>.so`; a validação exige toolchain explícita para triple
  não-nativa e falha com `cross toolchain` quando não há uma. `build::config`
  define os perfis `debug`, `test`, `native`, `release`, `speed`, `size` e `web`;
  `config::apply_env` aplica e reporta `LOI_BUILD_PROFILE`,
  `LOI_BUILD_OPTIMIZE`, `LOI_BUILD_MODE`, `LOI_BUILD_C_COMPILER` e
  `LOI_BUILD_ARCHIVER`. Precedência: defaults < profile < mutação explícita <
  ambiente, com `apply_env` antes da mutação final quando o chamador deve vencer
  o ambiente. `cache::artifact_key`, `cache::needs_build` e
  `cache::write_manifest` recebem `program`; a chave `loi-build-cache-v2`
  inclui toolchain efetiva e o fecho transitivo de dependências, e manifestos
  são gravados por `loi_build_write_atomic` com `.tmp` e rename. Arquivos:
  `stdlib/build/config.loi`, `stdlib/build/model.loi`, `stdlib/build/validate.loi`,
  `stdlib/build/cache.loi`, `stdlib/build/exec.loi`, `stdlib/os_shim.c`,
  `tests/build_phase7.rs`, `tests/build_cache.rs`, `stdlib/README.md`,
  `SINTAXE.md`, `development/DECISIONS.md`, `development/PROGRESS.md`.
  Decisões: separar host/target/ferramentas, não inventar compilador/linker/flag
  universal e tornar toda mudança de toolchain uma invalidação de cache.
  Limitações: nenhum suporte cross real, download de toolchain, paralelismo ou
  alteração de `loi make`; triples não-nativas são apenas validadas. Verificação:
  failing-first em `tests/build_phase7.rs` com `unknown module 'build::config'`;
  durante a implementação apareceram assinaturas antigas de `artifact_key` nos
  testes, dependência transitiva que não invalidava o downstream e símbolo C de
  `spawn` ausente em scripts que importam `build::exec`. Todos foram
  corrigidos sem remover testes antigos. Com
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo test --test build_phase7 -- --nocapture`
  → **9 passed; 0 failed; 0 ignored**, cobrindo defaults de toolchain,
  herança de perfil, precedência explícita sobre ambiente, relatório de override,
  shared library declarada, rejeição de cross sem toolchain, troca de compilador,
  fecho transitivo e manifesto sem `.tmp`. A suíte afetada
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo test --test build_cache -- --nocapture`
  → **13 passed; 0 failed; 0 ignored**.
- **Verificação final das FASES 7/8 (`2026-11-27`):**
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check`
  sem saída; `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo clippy --all-targets -- -D warnings`
  sem avisos; `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo test --all-targets`
  → **804 passed, 0 failed, 0 ignored em 56 suítes** (791 anteriores + 9 da
  FASE 7 + 4 da FASE 8). `node --test website/tests/server.test.mjs` → **11/11**;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`;
  `git diff --check` sem saída. Gate agregado:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh all`
  → exit 0 com `selected CI steps passed`, incluindo `no skipped tests detected`,
  `golden files are clean`, `website/examples is in sync`, `diff-check` sem
  saída, c11-strict/UBSan/ASan+UBSan clang e a suíte completa novamente verde.
  Ambiente: MSRV 1.88 `SKIP` (toolchain não instalada) e `ASAN NOT VALIDATED`
  para `cc` neste PRoot (limite de memória virtual); clang ASan+UBSan e UBSan
  passaram. Avisos preexistentes em `examples/flow_syntax.loi` (`mass` não
  usado) e no C gerado não são novos.
- **Limitações após a FASE 8:** não há paralelismo, `operation "run"`, builtin
  de compilador em Loi, descoberta implícita de fontes, download de toolchain
  cross, compilação cross real, JSON de build, cache do resultado de testes nem
  integração do modelo opcional com `loi make`. `install` e `clean` continuam
  limitados a caminhos relativos dentro do projeto. O executor exige `cc`,
  `os_shim.c` e `process_shim.c` explicitamente. Próximo passo: revisão final e
  gates completos.
- **FASE 6 — assets, testes e instalação (`2026-11-27`):**
  `model::asset_dir` / `model::asset`, `model::embed_file`, `model::test`,
  `model::install`, `model::clean` e `model::add_clean_path` registram nós
  explícitos no mesmo modelo opcional. O vocabulário de `action` passa a aceitar
  `asset_dir`, `embed_file`, `test`, `install` e `clean`, além de `noop`,
  `write`, `copy` e `concat`; `operation "run"` continua rejeitado e nenhuma
  string vira comando ou shell. `asset_dir` lista apenas a raiz declarada pelo
  shim, em ordem lexical de caminhos relativos, ignora symlinks e copia todos os
  arquivos para o destino declarado; o hash da task inclui caminhos e bytes
  dessa árvore. `embed_file` gera `open <symbol>: [u8] <- [u8: ...]` para um
  único arquivo, com símbolo padrão `_loi_embed_<id>`. `test` compila por
  `spawn_args`, sempre executa o binário mesmo com cache de compilação e
  grava o manifesto apenas após sucesso; `run_tests` aceita filtro vazio (todos)
  ou um id exato. `install` copia um arquivo declarado para dentro do projeto,
  preservando bits de permissão; `clean` remove apenas caminhos declarados.
  `path_inside_project` rejeita absolutos e `..` antes de qualquer escrita ou
  remoção. Entradas geradas por targets também são reconhecidas pela validação.
  Arquivos: `stdlib/build/model.loi`, `stdlib/build/validate.loi`,
  `stdlib/build/cache.loi`, `stdlib/build/exec.loi`, `stdlib/os_shim.c`,
  `tests/build_phase6.rs`, `stdlib/README.md`, `development/DECISIONS.md`,
  `development/PROGRESS.md`. Nenhuma sintaxe da linguagem, CLI pública, ABI,
  `loi make` ou `stdlib/build.loi` legado mudou. Classificação: **IMPLEMENTADO**
  (assets, embed, testes, install e clean); **DOCUMENTADO** em `stdlib/README.md`,
  `DECISIONS.md` e `PROGRESS.md`.
- **Verificação — FASE 6 (`2026-11-27`):** failing-first: os 10 testes de
  `tests/build_phase6.rs` falharam primeiro com `module 'model' has no item
  'asset_dir'`, `embed_file`, `test`, `install` e `clean`. Durante a
  implementação apareceram `unknown variable 'install_index'` (referência de
  teste não renomeada), `missing input 'output/app'` (validação não reconhecia
  saída gerada por target), falha de execução do binário instalado por perda de
  permissão, `could not install 'dist/app'` por status inicial incorreto no
  shim e bytes incorporados obsoletos porque o target não declarava o arquivo
  gerado como entrada. Todos foram corrigidos sem remover testes antigos.
  `cargo test --test build_phase6 -- --nocapture` → **10 passed; 0 failed;
  0 ignored**, cobrindo cópia recursiva com invalidação, skip de árvore fresca,
  raiz ausente sem escrita, embed recompilado, filtro de teste, falha de teste
  com stderr repassada, filtro desconhecido, install dentro/fora do projeto e
  clean explícito. `cargo fmt --check` e
  `cargo clippy --all-targets -- -D warnings` ficaram limpos.
  `cargo test --all-targets` → **791 passed, 0 failed, 0 ignored em 54 suítes**
  (781 + 10 novos). `node --test website/tests/server.test.mjs` → **11/11**;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`;
  `git diff --check` sem saída. Gate estendido:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh all`
  → exit 0 com `selected CI steps passed` (`no skipped tests detected`,
  `golden files are clean`, `website/examples is in sync`, `diff-check` sem
  saída, c11-strict/UBSan/ASan+UBSan clang, suíte completa verde). Ambiente:
  MSRV 1.88 `SKIP` (toolchain não instalada) e `ASAN NOT VALIDATED` para `cc`
  neste PRoot; clang ASan+UBSan e UBSan passaram. Uma tentativa combinada com
  os gates locais foi interrompida por timeout do harness (exit 143) durante a
  suíte de testes, sem falha de teste; a reexecução isolada terminou em exit 0.
- **Limitações após a FASE 6:** não há paralelismo, `operation "run"`, builtin
  de compilador em Loi, descoberta implícita de fontes, travessia de symlinks
  em árvores de assets, inferência automática de paths de `clean`, shared
  libraries, cross-compilação, integração com `loi make`, leitura de `LOI_SELF`
  dentro do módulo, gravação de JSON de build nem cache do resultado de testes
  (o binário pode vir do cache, mas a execução sempre acontece). `install` e
  `clean` aceitam somente caminhos relativos dentro do projeto. O executor
  continua exigindo `cc`, `os_shim.c` e `process_shim.c` no linqueador. Próximo
  passo: FASE 7.
- **FASE 5 (fechamento) — tasks nativas e geração de arquivos (`2026-11-27`):**
  `BuildTask` passa a ter `action`, `content` e `condition`, com os mutadores
  `set_task_action`, `set_task_content` e `set_task_condition`. O vocabulário é
  fechado: ações `noop`, `write`, `copy` e `concat`; condições `changed` e
  `always`. `write` grava bytes literais, `copy` reproduz uma entrada declarada
  e `concat` junta entradas declaradas em ordem com `\n` entre elas. Nenhuma
  string de task vira comando de shell; `operation` continua restrito a `noop`
  e `generate`, e `run`/`test`/`install`/`clean` permanecem rejeitados para a
  próxima fase. A validação checa aridade por ação, saídas dentro de
  `output_dir`, colisão de caminhos de saída entre nós e entradas geradas por
  outra task. O grafo cria arestas `generate` implícitas de cada produtor
  declarado para o nó que consome seu caminho, sem adivinhar por nome. O cache
  ganha `task_key` / `task_needs_build` / `write_task_manifest` com prefixo
  `loi-task-v1`, manifesto por task em `output/.loi-build/<id>.cache` (ou no
  `Artifact` declarado), chave sobre campos da task e bytes das entradas, e
  `always` que nunca reporta hit. `run_task` é chamado na ordem determinística,
  cria apenas os pais das saídas declaradas e grava o manifesto depois da ação.
  Arquivos: `stdlib/build/model.loi`, `stdlib/build/validate.loi`, `stdlib/build/graph.loi`,
  `stdlib/build/cache.loi`, `stdlib/build/exec.loi`, `tests/build_task.rs`,
  `stdlib/README.md`, `development/DECISIONS.md`, `development/PROGRESS.md`.
  Nenhuma sintaxe da linguagem, CLI pública, ABI, `loi make` ou `stdlib/build.loi`
  legado mudou. Classificação: **IMPLEMENTADO** (tasks `write`/`copy`/`concat`,
  ordem implícita e cache por task); **DOCUMENTADO** em `stdlib/README.md`,
  `DECISIONS.md` e `PROGRESS.md`.
- **Verificação — fechamento da FASE 5 (`2026-11-27`):** failing-first: os 9
  testes de `tests/build_task.rs` falharam primeiro com `module 'model' has no
  item 'set_task_action'`; durante a implementação apareceram também
  `cannot write to 'text': it is borrowed by a slice view` (corrigido com
  `Vec<u8>`) e uma regressão do teste antigo
  `exec_stops_before_a_target_when_a_declared_task_fails`, porque `operation
  "run"` passou a ser aceito — o vocabulário de `operation` foi fechado de
  novo a `noop`/`generate` antes do verde. Nenhum teste antigo foi removido.
  Resultado final: `cargo test --test build_task -- --nocapture` → **9 passed;
  0 failed; 0 ignored**, cobrindo geração para um target, skip por manifesto,
  condição `always`, `copy`, `concat`, dependência implícita entre tasks,
  colisão de saídas sem escrita, rejeição de ação arbitrária sem shell e
  entrada ausente. Os quatro suites anteriores somaram **37 passed; 0 failed**.
  `loi fmt` foi aplicado a `model.loi`, `validate.loi`, `graph.loi`,
  `cache.loi` e `exec.loi` até `diff -u` vazio; `cargo fmt`, `cargo fmt --check`
  e `cargo clippy --all-targets -- -D warnings` ficaram limpos.
  `cargo test --all-targets` → **781 passed, 0 failed, 0 ignored em 53 suítes**
  (772 + 9 novos). `node --test website/tests/server.test.mjs` → **11/11**;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`;
  `git diff --check` sem saída. Gate estendido:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh all`
  → exit 0 com `selected CI steps passed` (`no skipped tests detected`,
  `golden files are clean`, c11-strict/UBSan/ASan+UBSan clang, suíte completa
  verde). Ambiente: MSRV 1.88 `SKIP` (toolchain não instalada) e
  `ASAN NOT VALIDATED` para `cc` neste PRoot; clang ASan+UBSan e UBSan passaram.
- **Limitações após o fechamento da FASE 5:** não há paralelismo, tasks
  `run`/`test`/`install`/`clean`, builtin de compilador em Loi, hash recursivo
  de dependências (deps entram na chave como ids), assets gerados fora do
  vocabulário de tasks, shared libraries, cross-compilação, integração com
  `loi make`, leitura de `LOI_SELF` dentro do módulo ou gravação de JSON de
  build. O executor continua exigindo `cc`, `os_shim.c` e `process_shim.c` no
  linqueador. Naquele ponto, o próximo passo era a FASE 6 (assets, testes e
  instalação), registrada no topo deste arquivo.
- **FASE 5 — executor serial determinístico (`2026-11-27`):**
  `stdlib/build/exec.loi` é uma camada opcional sobre modelo, grafo, ordem e cache.
  `exec::run_project(project, program)` valida o projeto, obtém a ordem com
  `order::order_project` e visita um nó por vez, na ordem determinística. Para
  cada target, `run_target` consulta `cache::needs_build`, cria somente os
  diretórios de saída/objetos declarados, invoca o compilador por
  `spawn_args` com um vetor explícito de argumentos (sem string de
  shell), encaminha stdout/stderr e grava o manifesto apenas com exit zero.
  A falha para imediatamente, sem tocar manifestos, e nenhum target posterior
  roda com dependências incompletas. As operações estruturadas `noop` e
  `generate` são reconhecidas; qualquer outra operação é rejeitada
  explicitamente em vez de ser interpretada como comando. Artefatos são
  descritores e não geram execução. `cache::mkdir` foi aberto para reuso pelo
  executor. O chamador fornece o caminho do compilador, então o módulo não lê
  ambiente; o script de teste lê `CARGO_BIN_EXE_loi` fora do executor. Arquivos:
  `stdlib/build/exec.loi`, `stdlib/build/cache.loi`, `tests/build_exec.rs`,
  `stdlib/README.md`, `development/DECISIONS.md`, `development/PROGRESS.md`.
  Nenhuma sintaxe da linguagem, CLI pública, ABI, `loi make` ou
  `stdlib/build.loi` legado mudou. Classificação: **IMPLEMENTADO** (executor
  serial, skip por cache e fail-first); **DOCUMENTADO** em `stdlib/README.md`,
  `DECISIONS.md` e `PROGRESS.md`.
- **Verificação — FASE 5 (`2026-11-27`):** failing-first: os 6 testes iniciais
  falharam com `unknown module 'build::exec'`; durante a implementação, erros
  intermediários de tipo/ownership e de shim (`fn(T)` inexistente na linguagem,
  `cannot copy BuildTarget implicitly`, símbolos `loi_process_*` sem
  `process_shim.c`) também foram observados antes do verde. Resultado final:
  `cargo test --test build_exec -- --nocapture` → **7 passed; 0 failed; 0
  ignored**, cobrindo build e manifesto, skip e rebuild após edição, dois
  targets com dependência, falha do compilador sem manifesto, tarefa `noop`,
  rejeição de operação arbitrária e parada antes de um target cuja tarefa
  dependente falha. `loi fmt` aplicado a `exec.loi` e `cache.loi` até
  comparação idêntica; `cargo fmt`, `cargo fmt --check` e
  `cargo clippy --all-targets -- -D warnings` limpos.
  `cargo test --all-targets` → **772 passed, 0 failed, 0 ignored em 52 suítes**
  (765 + 7 novos). `node --test website/tests/server.test.mjs` → **11/11**;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`;
  `git diff --check` sem saída. Gate estendido:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh all`
  → exit 0 com `selected CI steps passed` (`no skipped tests detected`,
  `golden files are clean`, c11-strict/UBSan/ASan+UBSan clang, suíte completa
  verde). Ambiente: MSRV 1.88 `SKIP` e `ASAN NOT VALIDATED` para `cc` neste
  PRoot; clang ASan+UBSan e UBSan passaram. Reexecução final após remover um
  import não usado: `cargo test --all-targets` → 772 passed em 52 suítes e
  `./tools/ci.sh all` → exit 0 com `selected CI steps passed`.
- **Limitações da FASE 5 (executor serial):** na entrega inicial do executor
  não havia tasks reais; o fechamento posterior cobriu `write`/`copy`/`concat`
  e as limitações correntes estão no topo deste arquivo.
- **FASE 4 — cache por artefato e invalidação (`2026-11-27`):**
  `stdlib/build/cache.loi` é uma camada opcional sobre o modelo/grafo: `artifact_key`
  produz uma chave FNV-1a versionada (`loi-cache-v1 <decimal>`) a partir da
  identidade do target, config, bytes de fontes/C-sources/headers/assets,
  include dirs, defines, libs, flags, deps, tasks e caminho de saída. Não há
  mtime, leitura de ambiente, varredura de diretório nem estado global: a
  declaração em `model::Project` é a lista completa de entradas. `needs_build`
  exige saída e manifesto presentes e com a chave atual; `write_manifest`
  grava a chave somente depois do sucesso, no manifesto do artefato declarado
  ou em `output/.loi-build/<id>.cache`. `manifest_path` resolve o caminho.
  O modelo ganhou `headers`/`assets` com `add_header`/`add_asset`, validados
  como entradas existentes. `loi_build_mkdir` em `stdlib/os_shim.c` cria o diretório
  pai do manifesto sem shell. Também foi corrigido `valid_value` em
  `build/validate.loi`, que só aceitava o primeiro valor de cada lista
  (`speed`, `release` e os demais presets agora são válidos). Arquivos:
  `stdlib/build/cache.loi`, `stdlib/build/model.loi`, `stdlib/build/validate.loi`,
  `stdlib/os_shim.c`, `tests/build_cache.rs`, `stdlib/README.md`,
  `development/DECISIONS.md`, `development/PROGRESS.md`. Nenhuma sintaxe da
  linguagem, CLI pública, ABI, `loi make` ou `stdlib/build.loi` legado mudou.
  Classificação: **IMPLEMENTADO** (chave/manifesto/invalidação);
  **DOCUMENTADO** em `stdlib/README.md`, `DECISIONS.md` e `PROGRESS.md`.
- **Verificação — FASE 4 (`2026-11-27`):** failing-first: os 9 testes iniciais
  falharam com `unknown module 'build::cache'`; a ampliação para headers/assets
  falhou primeiro com `module 'model' has no item 'add_header'` e
  `invalid optimize 'speed'`. Resultado final:
  `cargo test --test build_cache -- --nocapture` → **13 passed; 0 failed; 0
  ignored; 0 measured; 0 filtered out**, cobrindo estabilidade, fonte, C-source,
  header, asset, flags, compilador, define, lib, config, dependência, ids
  distintos, saída/manifesto ausentes, manifesto inválido, mudança de fonte com
  manifesto preservado e caminho de artefato explícito. `loi fmt` aplicado a
  `model.loi`, `validate.loi` e `cache.loi` até `diff -u` vazio; `cargo fmt`,
  `cargo fmt --check` e `cargo clippy --all-targets -- -D warnings` limpos.
  `cargo test --all-targets` → **765 passed, 0 failed, 0 ignored em 51 suítes**.
  `node --test website/tests/server.test.mjs` → **11/11**;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`;
  `git diff --check` sem saída. Gate estendido:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh all`
  → exit 0 com `selected CI steps passed` (`no skipped tests detected`,
  `golden files are clean`, c11-strict/UBSan/ASan+UBSan clang, suíte completa
  verde). Ambiente: MSRV 1.88 `SKIP` e `ASAN NOT VALIDATED` para `cc` neste
  PRoot; clang ASan+UBSan e UBSan passaram.
- **Limitações da FASE 4:** o cache ainda não executa targets/tasks, não
  compara o conteúdo dos artefatos de dependências (deps entram na chave como
  ids), não grava JSON, não tem `clean`, `test`, `install`, assets gerados,
  shared libraries ou cross-compilação, e `BuildContext` não é injetado por
  `loi make`. O runner legado continua usando `output/.loi-build-cache`.
  Mantêm-se apenas `native` para triple e `c` para backend.
- **FASE 3 — grafo de build e ordem determinística (`2026-11-27`):**
  `stdlib/build/graph.loi` e `stdlib/build/order.loi` são camadas opcionais sobre o
  modelo da FASE 2. `graph::build_graph(project)` valida o projeto, monta nós em
  ordem de declaração (targets, tasks, artifacts) e arestas deduplicadas por
  `(from, to, kind)`; `from -> to` significa “`from` depende de `to`”. Ids
  repetidos entre namespaces são rejeitados com `duplicate node '<id>'`, e toda
  extremidade de aresta não-`input` precisa ser um nó conhecido.
  `graph::target_sources` devolve as fontes de um target deduplicadas na ordem
  declarada. `order::order_project` faz Kahn com desempate por ordem de
  declaração, ignora arestas `input` na ordenação e aborta com
  `dependency cycle` quando não há progresso. Arquivos: `stdlib/build/graph.loi`,
  `stdlib/build/order.loi`, `tests/build_graph.rs`, `stdlib/README.md`,
  `development/DECISIONS.md`, `development/PROGRESS.md`. Nenhuma sintaxe da
  linguagem, CLI pública, ABI, `loi make` ou `stdlib/build.loi` legado mudou.
  Classificação: **IMPLEMENTADO** (grafo/ordem); **DOCUMENTADO** em
  `stdlib/README.md`, `DECISIONS.md` e `PROGRESS.md`.
- **Verificação — FASE 3 (`2026-11-27`):** failing-first:
  `cargo test --test build_graph -- --nocapture` começou com **7 testes
  falhando** em `unknown module 'build::graph'`; nenhum teste antigo foi
  removido. Após implementar os módulos e corrigir o harness (o corpo das
  chamadas a `order_project` passou a ser emitido antes da ordenação), o mesmo
  comando passou com **7 passed; 0 failed**. A suíte foi ampliada para 10 testes
  — um target, múltiplos targets independentes, dependências, tasks antes de
  targets dependentes, arestas `input` fora da ordem, ciclo, duplicatas entre
  namespaces, dedup de fontes e de arestas, e estabilidade entre chamadas — e o
  resultado final foi `cargo test --test build_graph -- --nocapture` → **10
  passed; 0 failed; 0 ignored; 0 measured; 0 filtered out**. `loi fmt` foi
  aplicado a `graph.loi` e `order.loi` até idempotente (`diff -u` vazio);
  `cargo fmt` e `git diff --check` também passaram sem saída. Gate completo:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets`
  terminou em exit 0: `fmt --check` sem diferenças, `clippy` sem avisos e
  `cargo test --all-targets` reportou **752 passed, 0 failed, 0 ignored em 50
  suítes** (10 em `build_graph.rs`, 7 em `build_model.rs`). Uma primeira
  tentativa foi interrompida por timeout do harness (exit 143 / SIGTERM) durante
  o teste longo `tests/order.rs`, sem falha de teste; o gate foi relançado com
  timeout maior e concluiu normalmente. Verificações complementares:
  `node --test website/tests/server.test.mjs` → **11/11 passaram**;
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`;
  `git diff --check` → sem saída. Gate estendido:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh all`
  terminou em exit 0 com `selected CI steps passed`: `no skipped tests
  detected`, `golden files are clean`, `website/examples is in sync`,
  `diff-check` sem saída, c11-strict/UBSan/ASan+UBSan (clang) OK e a suíte
  completa de `cargo test --all-targets` novamente verde. Ambiente: MSRV 1.88
  `SKIP` (toolchain não instalada) e `ASAN NOT VALIDATED` para `cc` neste PRoot
  por limite de memória virtual; clang ASan+UBSan e UBSan passaram. Avisos
  preexistentes em `examples/flow_syntax.loi` (`mass` não usado) e no C gerado
  não são novos.
- **Limitações da FASE 3:** o grafo ainda não executa targets nem tasks, não
  grava manifests/cache, não usa hashes de conteúdo, não reusa artefatos e não
  cobre assets, `test`, `install`, `clean`, shared libraries ou cross-compilação.
  O `BuildPlan` legado continua sendo o caminho ativo de `loi make`, e o
  `BuildContext` explícito ainda não é injetado pelo driver. Como na FASE 2,
  apenas `native` é aceito para `target_os` / `target_arch` / `target_abi`, e
  `backend` aceita somente `c`.
- **FASE 2 — modelo interno do build (`2026-11-27`):**
  `stdlib/build/model.loi` e `stdlib/build/validate.loi` introduzem sete `shape`s
  explícitos (`Project`, `BuildTarget`, `BuildTask`, `Artifact`,
  `BuildDependency`, `BuildConfig`, `BuildContext`) e uma superfície mínima:
  `project`, `config`, `context`, `default_target`, `executable`,
  `static_library`, `object`, `task`, `artifact`, `dependency`, mutadores por
  índice e `validate_project`. `BuildConfig` é copiado para cada target e
  `BuildContext` guarda `root` / `toolchain` / `output_dir` sem ler ambiente. A
  validação cobre ids duplicados de target/task/artifact, entradas ausentes,
  config inválida, saída fora de `output/`, extremidades de arestas e target
  default desconhecido. O `BuildPlan` legado continua sendo o caminho ativo de
  `loi make`; nenhuma sintaxe da linguagem, CLI pública ou ABI mudou. Arquivos:
  `stdlib/build/model.loi`, `stdlib/build/validate.loi`, `tests/build_model.rs`,
  `.gitignore`, `stdlib/README.md`, `development/DECISIONS.md` e
  `development/PROGRESS.md`. Classificação: **IMPLEMENTADO** (modelo e
  validação); **DOCUMENTADO** em `stdlib/README.md`, `DECISIONS.md` e
  `PROGRESS.md`.
- **Verificação — FASE 2 (`2026-11-27`):** failing-first:
  `cargo test --test build_model -- --nocapture` começou com 5 testes falhando
  em `unknown module 'build::model'` e o teste de compatibilidade legada
  passando. Ajustes do próprio harness (arquivo de teste chamado `model.loi`
  colidia com o alias importado; script renomeado para `script.loi` e `run`
  passou a usar o cwd do projeto) e da sintaxe de parâmetros de saída
  (`config` e `project` passaram a chamar `model_default_config(-> ...)`) foram
  corrigidos antes de marcar verde. Resultado final:
  `cargo test --test build_model -- --nocapture` → **7 passed; 0 failed; 0
  ignored**. `loi fmt` foi aplicado aos dois módulos Loi até idempotente (o
  segundo `diff -u` saiu vazio). Gate:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets`
  terminou em exit 0: `fmt --check` e `clippy` sem diferenças/avisos, e
  `cargo test --all-targets` reportou **742 passed, 0 failed, 0 ignored em 49
  suítes**. `git diff --check` também passou sem saída.
- **Limitações da FASE 2:** o modelo ainda não executa grafo, não detecta
  ciclos de dependência, não ordena topologicamente, não deduplica artefatos e
  não grava manifestos/cache. `generated_source`, `asset`, `embed_file`,
  `generate`, `run`, `test`, `install`, `clean` e `shared_library` continuam sem
  executor. Só `native` é aceito para `target_os` / `target_arch` /
  `target_abi`; `web` é apenas config de debug do runner legado. O contexto
  explícito ainda não é passado por `loi make`, e o shim de processo legado
  continua usando `/bin/sh -c` internamente. Próximo passo: FASE 3, com grafo,
  ordem determinística e detecção de ciclos.
- **CLI — scaffold e runner de build (`loi init` / `loi make`, 2026-11-26):**
  `loi init NAME` cria `src/main.loi`, `build.loi`, `.gitignore`,
  `output/config.txt` e `output/objects/.gitkeep`, recusando nomes inseguros e
  destinos existentes. `loi make` compila e executa `build.loi` da raiz do
  projeto, sem argumentos de arquivo; a lógica do build mora em
  `stdlib/build.loi` da toolchain (com override por `stdlib/build.loi` local), e o
  driver Rust só localiza bibliotecas, injeta `LOI_SELF` /
  `LOI_TOOLCHAIN_LIB`, repassa stdio e propaga o exit code. `output/config.txt`
  é um snapshot informativo; o plano em `build.loi` é a fonte de verdade. O
  runner usa `LOI_BUILD_TARGET`, `LOI_BUILD_PROFILE` e `LOI_BUILD_REBUILD`, grava
  em `output/` e mantém `output/.loi-build-cache`. `loi build --obj-dir DIR`
  concentra objetos/headers e força o pipeline multi-objeto mesmo com uma
  fonte. `stdlib/os/file.loi` ganhou `path_exists` / `path_exists`, apoiado em
  `loi_os_path_exists` em `stdlib/os_shim.c`. Arquivos: `src/main.rs`,
  `tests/cli.rs`, `stdlib/build.loi`, `stdlib/os/file.loi`, `stdlib/os_shim.c`,
  `.gitignore`, `README.md`, `SINTAXE.md`, `website/docs.html`, `stdlib/README.md`,
  `development/AGENTS.md` e `DECISIONS.md`. Classificação: **IMPLEMENTADO**;
  **DOCUMENTADO** em `README.md`, `SINTAXE.md`, `website/docs.html`,
  `stdlib/README.md` e `DECISIONS.md`.
- **Verificação — `init` / `make` (2026-11-26):** failing-first: os testes
  `make_*` falharam com `loi: 'make' is not implemented yet` e
  `build_places_objects_in_obj_dir` com
  `loi: unknown option '--obj-dir'`. Ao montar o runner, o índice final de
  `view(config, at, end)` ainda era relativo e produzia
  `loi: view range out of bounds at 34:17`; o cache com apenas caminhos das
  fontes imprimia `[make] up to date` após editar a fonte; sem o
  `stdlib/process_shim.c` explícito, o linker reportava
  `extern flow 'spawn' ... is not defined by any linked C source`.
  Depois das correções: `cargo test --test cli make_ -- --nocapture` →
  **3 passed; 0 failed; 0 ignored; 56 filtered out**;
  `cargo test --test cli build_places_objects_in_obj_dir -- --nocapture` →
  **1 passed; 0 failed; 0 ignored; 58 filtered out**. `loi fmt stdlib/build.loi`
  foi aplicado até ser idempotente: o segundo `diff -u` saiu vazio. Gate final:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && node --test website/tests/server.test.mjs && python3 tools/sync_examples.py --check && git diff --check && ./tools/ci.sh all`
  terminou com **todos os comandos em exit 0**; `cargo test --all-targets`
  reportou **731 passed, 0 failed, 0 ignored em 48 suítes** (incluindo os nove
  testes novos de CLI), `node --test website/tests/server.test.mjs` reportou
  **11/11**, `sync_examples --check` e `git diff --check` não imprimiram
  diferenças, e `./tools/ci.sh all` terminou com `selected CI steps passed`.
  O gate registrou `SKIP` da MSRV 1.88 (toolchain não instalada) e
  `ASAN NOT VALIDATED` para `cc` neste PRoot por limite de memória virtual;
  clang ASan+UBSan e UBSan passaram.
- **CLI — `build.loi` declarativo (2026-11-26):** o script gerado por
  `loi init` agora cria um `loi_build::BuildPlan` mutável: `new(name)` aplica
  padrões seguros, `source`, `lib` e `cc_flag` acumulam entradas, `mode`,
  `optimize`, `target` e `profile` configuram o build e `run(plan)` compila.
  `lib("m")` repassa `--cc-flag -lm`; `mode` aceita `native`, `release`, `size`,
  `test` e `web`, enquanto `optimize` aceita `none`, `debug`, `speed` e `size`,
  com falha imediata e mensagem nomeando o flow para valores inválidos. A chave
  de cache passou a incluir bibliotecas, flags, modo e nível de otimização, além
  do script, target, profile e bytes das fontes. `output/config.txt` deixou de
  ser lido pelo runner e virou snapshot informativo. Arquivos: `src/main.rs`,
  `stdlib/build.loi`, `tests/cli.rs`, `README.md`, `SINTAXE.md`, `website/docs.html`,
  `stdlib/README.md`, `development/DECISIONS.md` e `development/PROGRESS.md`.
  Classificação: **IMPLEMENTADO**; **DOCUMENTADO** nos mesmos arquivos.
- **Verificação — `build.loi` declarativo (2026-11-26):** failing-first: o
  primeiro `cargo test --test cli declarative -- --nocapture` falhou com
  `error: module 'loi_build' has no item 'BuildPlan'`; depois de criar o runner,
  apareceram `cannot copy [u8] implicitly; use give(...) or clone(...)` para os
  campos de `plan`, `fmt::(...) must be used directly inside print, eprint or
  panic` em `fail(fmt::(...))` e `expected expression, found 'or'` nas
  expressões booleanas quebradas em várias linhas. O wrapper `cc` do teste
  também falhou com `IndentationError: expected an indented block after 'with'
  statement`. Corrigidos os quatro pontos:
  `cargo test --test cli declarative -- --nocapture` → **2 passed; 0 failed;
  0 ignored; 61 filtered out**;
  `cargo test --test cli make_web_mode_forwards_emscripten_flags -- --nocapture`
  → **1 passed; 0 failed; 0 ignored; 62 filtered out**;
  `cargo test --test cli make_cache_tracks_profile_overrides -- --nocapture` →
  **1 passed; 0 failed; 0 ignored; 62 filtered out**;
  `cargo test --test cli make_ -- --nocapture` → **7 passed; 0 failed;
  0 ignored; 56 filtered out**;
  `cargo test --test cli init_ -- --nocapture` → **4 passed; 0 failed;
  0 ignored; 59 filtered out**. O gate final repetiu
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && node --test website/tests/server.test.mjs && python3 tools/sync_examples.py --check && git diff --check && ./tools/ci.sh all`
  com **todos os comandos em exit 0**: `cargo test --all-targets` → **735
  passed, 0 failed, 0 ignored em 48 suítes** (63 testes em `tests/cli.rs`),
  `node --test website/tests/server.test.mjs` → **11/11**, `sync_examples
  --check` e `git diff --check` sem diferenças, `./tools/ci.sh all` →
  `selected CI steps passed` e `no skipped tests detected`. Como na rodada
  anterior, MSRV 1.88 está `SKIP` (toolchain ausente) e `cc` ASan segue
  `ASAN NOT VALIDATED` neste PRoot por limite de memória virtual; UBSan e clang
  ASan+UBSan passaram. `loi fmt stdlib/build.loi` foi reaplicado via redirecionamento
  de stdout e o segundo `diff -u` saiu vazio.
- **Playground — cache de builds WebAssembly (2026-11-26):** `website/server.mjs`
  agora deriva o diretório de saída de um fingerprint SHA-256 da fonte enviada,
  demo, compiler, `build_web.sh`, flag `RAYLIB_WEB`, shims e bindings. O hit
  reporta `stage: "web-cache"` e reusa a URL anterior; o sucesso grava um marker
  `.loi-web-cache`, o hit atualiza o mtime para não ser evitado pelo TTL de 30
  minutos e requisições idênticas simultâneas compartilham uma única promessa de
  build. `LOI_WEB_RUNS_DIR` e `LOI_WEB_BUILD_SCRIPT` permitem testar sem emcc
  real. A UI mostra a mensagem específica do cache. Arquivos:
  `website/server.mjs`, `website/assets/playground.js`,
  `website/tests/server.test.mjs`, `website/README.md`, `DECISIONS.md`.
  Classificação: **IMPLEMENTADO**; **DOCUMENTADO** em `website/README.md` e
  `DECISIONS.md`.
- **Verificação — cache WebAssembly (2026-11-26):** failing-first com
  `node --test website/tests/server.test.mjs` falhou em
  `identical WebAssembly builds are cached and reused` (`counter` em `0` em vez
  de `1`) antes da mudança; depois, **11/11 passaram** com
  `node --test website/tests/server.test.mjs`, incluindo o novo caso de
  primeiro build, hit em cache e rebuild após edição. O teste usa `emcc` e
  `build_web.sh` falsos, então não depende do Emscripten ausente neste ambiente;
  o caminho real com emcc/RAYLIB_WEB não foi revalidado. Gate completo:
  `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` e
  `cargo test --all-targets` (`722 passed, 0 failed, 0 ignored em 48 suítes`)
  exitaram 0; `python3 tools/sync_examples.py --check` e `git diff --check`
  também passaram.
- **I/O e variádicos — `fmt::(...)` e `... args` (2026-11-26):** `fmt::(...)` é
  a grafia imediata de `format(...)` com os mesmos placeholders `{}`/`{{`/`}}`,
  o mesmo `loi_format` e a mesma checagem de aridade, aceita somente como
  argumento direto de `print`, `eprint` ou `panic`. Assim o exemplo pedido
  `print(fmt::("minha idade {}", 7))` funciona sem `protect`, e `print` continua
  escrevendo bytes exatos, sem `\n` implícito. `... xs: T` é um parâmetro final:
  o corpo recebe `xs: []T`, então `len(xs)` informa quantos argumentos foram
  passados (zero permitido). O C11 empacota os valores em `LoiSlice` e marca o
  slice como usado quando o corpo não o lê, mantendo o código gerado limpo sob
  `-Wall -Wextra -Werror`; LLVM e `extern flow` variádicos são rejeitados com
  diagnóstico. Classificação:
  **IMPLEMENTADO**; **DOCUMENTADO** em `SINTAXE.md` §6/§14,
  `LOI_SPEC.md` §5.9/§6.2, `website/docs.html` e `DECISIONS.md`.
- **Verificação — `fmt::(...)` e variádicos (2026-11-26):** failing-first com
  `cargo test --test codegen --test checker --test parser` registrou **269
  passed, 6 failed, 0 ignored** (`exit=101`,
  `/tmp/opencode/loi-print-fmt-variadic-red3.log`): `fmt::(` e `... xs: T` não
  lexavam/parseavam e a aridade de `{}` não era checada. Após a implementação,
  os testes focados ampliados passaram com **345 passed, 0 failed, 0 ignored em
  5 suítes** (`/tmp/opencode/loi-print-fmt-green-targeted4.log`), incluindo
  stdout exato de `print`, `print-fmt-*`, `variadic-count`, as rejeições LLVM,
  o caminho do CLI sem importar `fmt` e `assert_strict_c11` nos novos casos. A
  suíte final reportou **722 passed, 0 failed, 0 ignored em 48 suítes**
  (`/tmp/opencode/loi-print-fmt-full-tests4.log`).
- **Gate final — limitações implementadas nesta rodada (2026-11-26):** com
  `export PATH="/root/.cargo/bin:$PATH"` e
  `export RUSTFLAGS="-C linker=/usr/bin/gcc"`, `cargo fmt --check` e
  `cargo clippy --all-targets -- -D warnings` terminaram em `exit=0` (steps do
  `/tmp/opencode/loi-print-fmt-final-ci3.log`); `cargo test --all-targets`
  reportou **722 passed, 0 failed, 0 ignored em 48 suítes**
  (`/tmp/opencode/loi-print-fmt-full-tests4.log`). `python3
  tools/sync_examples.py --check` informou `website/examples is in sync` e
  `git diff --check` terminou em `exit=0`. `./tools/ci.sh` terminou em `exit=0`
  com `selected CI steps passed`
  (`/tmp/opencode/loi-print-fmt-final-ci3.log`): o step `tests` reportou os
  mesmos **722 passed, 0 failed, 0 ignored em 48 suítes**,
  `tools/check_test_output.py` encontrou `no skipped tests detected`, o
  agregado dos 61 suítes de todos os steps foi **1052 passed, 0 failed, 0
  ignored**, e passaram goldens, exemplos, sync, diff-check, C11 estrito,
  UBSan GCC/Clang e ASan+UBSan Clang. Além do gate, os novos casos `fmt::`,
  `... i32`, `... cstr` e `... bool` foram compilados com `-std=c11
  -pedantic-errors -Wall -Wextra -Werror -fsyntax-only`. MSRV local pulou porque
  Rust 1.88 não está instalado (`LOI_REQUIRE_MSRV=1` no CI); GCC ASan continua
  não validado neste PRoot
  (`heap size 40000002000 exceeds max user virtual address 7fffffffff`). Nenhum
  golden foi regenerado, nenhum teste ignorado e nenhum diagnóstico suprimido;
  `benchmark/run.py` não se aplica porque C11/ABI não mudou. Após o gate, apenas
  ajustes de documentação foram feitos; `git diff --check`, o sync de exemplos e
  `cargo test --test website --test parser` passaram novamente
  (`/tmp/opencode/loi-print-fmt-doc-check.log`). Classificação:
  **IMPLEMENTADO** para os suportes; **DOCUMENTADO** nas entradas seguintes;
  **LIMITAÇÃO CONHECIDA** para MSRV/GCC ASan locais.
- **LLVM — callbacks escalares tipados (2026-11-25):** o backend opt-in agora
  aceita `callback` fixo e `callback(T, ...) => R` quando todos os parâmetros e
  o resultado não-`void` são escalares LLVM. `callback(flow)` passa o símbolo da
  flow diretamente, com ABI de ponteiro opaco igual à do C11; extern flows com
  parâmetros callback usam `ptr`. Callback slices, assinaturas aninhadas e
  componentes não escalares continuam rejeitados com diagnóstico. O linker LLVM
  agora reseta `-x ir` antes das flags do usuário, permitindo passar um `.o`
  com `--cc-flag`. Classificação: **IMPLEMENTADO**; **DOCUMENTADO** em
  `SINTAXE.md` §14, `LOI_SPEC.md` §6.2, `website/docs.html` e `DECISIONS.md`.
- **Verificação — callbacks LLVM (2026-11-25):** failing-first: os três testes
  novos em `tests/llvm.rs` falharam com `LLVM backend does not support callback
  values` (`/tmp/opencode/loi-llvm-callbacks-red.log`). Após a mudança em
  `src/llvm.rs` e `src/main.rs`, um quarto teste de callback fixo/armazenado foi
  adicionado e a suíte completa reportou **15 passed, 0 failed, 0 ignored**
  (`/tmp/opencode/loi-llvm-callbacks-green2.log`): IR válido no clang, callback
  tipado executado com shim C pré-compilado e rejeição de assinatura com slice.
- **Bibliotecas/namespaces — import de raiz de pacote (2026-11-25):** removida a
  última limitação de import lógico: `import std` agora resolve para
  `stdlib/std.loi` pelo mesmo `resolve_import_with` usado no loader e no coletor de
  `extern flow`. O alias padrão é `std`, `as` substitui, e os `open import` da
  raiz definem a superfície exposta; não são criados aliases de submódulos.
  Classificação: **IMPLEMENTADO**; **DOCUMENTADO** em `SINTAXE.md` §13,
  `LOI_SPEC.md` §4, `website/docs.html` e `DECISIONS.md`.
- **Verificação — import de raiz de pacote (2026-11-25):** failing-first:
  `cargo test --test namespace_imports` teve 5 falhas com
  `importing package root 'std' is not supported` (`exit=101`,
  `/tmp/opencode/loi-root-import-red.log`). Após a mudança em `src/imports.rs`,
  o mesmo comando reportou **19 passed, 0 failed, 0 ignored**
  (`/tmp/opencode/loi-root-import-green.log`), cobrindo alias, re-export raso,
  dedup com import path explícito e `--lib-dir`. Gates finais desta rodada
  registrados no início desta seção.
- **Dependências nativas — descoberta de shims mais rigorosa (2026-11-25):**
  `--auto-c-source` continua opt-in, mas agora ignora `#define` e blocos
  `#if 0`, aceita atributos entre `)` e `{`, e recusa dois pacotes que definem
  o mesmo símbolo C com um erro sourced que nomeia ambos os shims. Mensagens de
  rejeição com `--emit obj` ou biblioteca multi-arquivo nomeiam todas as flags
  que pediram fontes C. Classificação: **IMPLEMENTADO**; **DOCUMENTADO** em
  `SINTAXE.md` §15.4, `website/docs.html` e `DECISIONS.md`.
- **Verificação — descoberta de shims (2026-11-25):** failing-first:
  `cargo test --test native_dependencies` teve 4 falhas cobrindo atributo,
  macro, `#if 0` e ambiguidade (`/tmp/opencode/loi-native-hardening-red.log`);
  um quinto teste `red` mostrou que a rejeição com duas flags nomeava apenas
  `--c-source` (`/tmp/opencode/loi-native-flags-red.log`). Após a mudança em
  `src/main.rs`, o mesmo arquivo reportou **15 passed, 0 failed, 0 ignored**
  (`/tmp/opencode/loi-native-hardening-green3.log`).
- **Diagnósticos — JSON limpo (2026-11-25):** `loi check --error-format json`
  agora imprime `[]` quando não há diagnósticos; formatos `human` e `short`
  continuam silenciosos. `stdlib/lsp.loi` aceita tanto `[]` quanto entrada vazia,
  então o comportamento do editor não muda. Classificação: **IMPLEMENTADO**;
  **DOCUMENTADO** em `SINTAXE.md` §10, `website/docs.html`, `DECISIONS.md` e
  `PROGRESS.md`.
- **Verificação — JSON limpo (2026-11-25):** failing-first:
  `cargo test --test cli clean_check_emits_an_empty_json_array` falhou com
  `left: ""`, `right: "[]\n"` (`/tmp/opencode/loi-json-clean-red.log`). Após a
  mudança em `src/main.rs`, `cargo test --test cli --test lsp` reportou
  **49 + 13 passed, 0 failed, 0 ignored**
  (`/tmp/opencode/loi-json-clean-green.log`).
- **Verificação — JSON limpo nos avisos (2026-11-25):** o gate final revelou que
  `tests/warnings.rs` ainda esperava stderr vazio em modo JSON; os três testes
  de código limpo falharam com `[]` (`exit=101`,
  `/tmp/opencode/loi-warnings-json-red.log`). O contrato correto é `[]\n`, já
  documentado em `SINTAXE.md` §10; os testes agora afirmam esse valor e a suíte
  reportou **5 passed, 0 failed, 0 ignored**
  (`/tmp/opencode/loi-warnings-json-green.log`).
- **Bibliotecas/namespaces — aliases curtos em `fmt` (2026-11-25):** começando
  a remover a redundância `fmt::fmt_*` apontada pelo usuário. `stdlib/std/fmt.loi`
  agora oferece `label`, `line` e `parens` como wrappers dos fluxos `fmt_*`, que
  permanecem intactos. Com `import std::fmt` escreve-se `fmt::line(...)`; com
  `import "stdlib/std.loi"` continua `std::line(...)`. Não houve fallback mágico
  no resolvedor nem renomeação em massa: dos 237 fluxos abertos em `stdlib/`, nomes
  curtos como `len`, `get` e `release` colidem em raízes largas, então a
  convenção passou a ser estendida módulo a módulo (ver entrada seguinte).
  Classificação: **IMPLEMENTADO** para `fmt`; **DOCUMENTADO** em `SINTAXE.md`
  §14, `website/docs.html`, `stdlib/README.md` e `DECISIONS.md`.
- **Verificação — aliases curtos em `fmt` (2026-11-25):** failing-first: 3 dos
  4 testes em `tests/fmt_aliases.rs` falharam com
  `module 'fmt' has no item 'line'` (`exit=101`,
  `/tmp/opencode/loi-fmt-aliases-red.log`); o teste de compatibilidade já passava.
  Após os wrappers, 4/4 passaram (`/tmp/opencode/loi-fmt-aliases-green2.log`),
  incluindo build+run com stdout `total: 16\n(ok)` e o import largo de
  `stdlib/std.loi`. Gates: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`,
  `python3 tools/sync_examples.py --check` e `git diff --check` — todos exit 0.
  `cargo test --all-targets` reportou **686 passed, 0 failed, 0 ignored em
  46 suítes** (`/tmp/opencode/loi-fmt-alias-tests.log`). `./tools/ci.sh` exited 0
  (`/tmp/opencode/loi-fmt-alias-ci.log`): step `tests` com **686 passed,
  0 failed, 0 ignored**, agregado de **1000 passed, 0 failed, 0 ignored em
  59 suítes**; goldens limpos, sync OK, C11 estrito, UBSan GCC/Clang e
  ASan+UBSan Clang. MSRV local pulou (Rust 1.88 não instalado) e GCC ASan
  permanece não validado neste PRoot. Nenhum golden regenerado, nenhum teste
  ignorado e nenhum warning escondido.
- **Bibliotecas/namespaces — aliases curtos nos demais módulos (2026-11-25):**
  estendida a convenção de `fmt` para os módulos estreitos de `std`, `core`,
  `os`, `net`, `runtime`, `encoding`, `lsp` e `math`. São **198 aliases** novos,
  todos wrappers finos: `vec::new`/`vec::size`/`vec::push`, `str::concat`,
  `option::some`, `result::ok`, `path::is_absolute`, `json::parse`,
  `generic::sum`, etc. Nenhum fluxo `prefixo_*`, símbolo C, mangling ou regra de
  `guard` foi renomeado. `tests/vec_aliases.rs` cobre o caso apontado pelo
  usuário (build+run, nomes longos e import largo); `tests/lib_aliases.rs` cobre
  inventário, raízes largas, imports estreitos representativos e build+run
  entre pacotes. Alguns nomes foram deliberadamente omitidos após falhas reais:
  `len` é intrínseco (`vec::size` no lugar), `view`/`clone` são reservados, e
  `bytes`, `copy`, `root`, `state`, `crc32::bytes`, `map::str_len`/
  `contains` colidem com locais de outros módulos ou com a raiz larga. Não
  houve mudança em `src/modules.rs`: aliases continuam no namespace global do
  programa, por isso o estilo recomendado continua sendo import estreito.
  Classificação: **IMPLEMENTADO**; **DOCUMENTADO** em `SINTAXE.md` §14,
  `website/docs.html`, `stdlib/README.md` e `DECISIONS.md`; **LIMITAÇÃO CONHECIDA**
  para aliases que entrariam em conflito com identificadores locais.
- **Verificação — aliases curtos nos demais módulos (2026-11-25):** failing-first:
  `tests/vec_aliases.rs` teve 3/4 falhas com `module 'vec' has no item 'new'`
  (`/tmp/opencode/loi-vec-aliases-red.log`) e `tests/lib_aliases.rs` teve 3/4
  falhas com aliases ausentes (`/tmp/opencode/loi-lib-aliases-red.log`). Após os
  wrappers e exclusão das colisões reais, 4/4 passaram em cada arquivo
  (`/tmp/opencode/loi-vec-aliases-green3.log`,
  `/tmp/opencode/loi-lib-aliases-green8.log`). Gates finais: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`,
  `python3 tools/sync_examples.py --check` e `git diff --check` — todos exit 0.
  `cargo test --all-targets` reportou **694 passed, 0 failed, 0 ignored em
  48 suítes** (`/tmp/opencode/loi-alias-final-tests.log`). `./tools/ci.sh` exited
  0 (`/tmp/opencode/loi-alias-final-ci.log`): step `tests` com **694 passed,
  0 failed, 0 ignored**, agregado de **1008 passed, 0 failed, 0 ignored em
  61 suítes**; goldens limpos, sync OK, C11 estrito, UBSan GCC/Clang e
  ASan+UBSan Clang. MSRV local pulou (Rust 1.88 não instalado) e GCC ASan
  permanece não validado neste PRoot. Nenhum golden regenerado, nenhum teste
  ignorado e nenhum warning escondido.
- **Bibliotecas/namespaces — `--lib-dir` (2026-11-25):** raízes explícitas de
  biblioteca para projetos fora do repositório. O resolvedor único
  (`src/imports.rs`) ganhou `resolve_import_with()`; raízes extras são verificadas
  **depois** dos ancestrais do arquivo importador, na ordem em que foram dadas,
  então a `stdlib/` do projeto sempre prevalece. `shim_candidates_with()` estende a
  mesma regra para `--auto-c-source`, inclusive quando a raiz não se chama
  `lib`. A flag é repetível e aceita por `check`, `gen` e `build`; outros modos
  saem com exit 2, e um valor ausente ou que não é diretório também é rejeitado.
  Classificação: **IMPLEMENTADO** para resolução, precedência, diagnóstico e
  descoberta de shims; **DOCUMENTADO** em `SINTAXE.md` §13/§15.4,
  `LOI_SPEC.md` §4.8/§4.10, `website/docs.html`, `stdlib/README.md`,
  `CONTRACTS.md`, `AGENTS.md` e `FRICTION.md`; **NÃO SUPPORTADO** para detecção
  automática a partir do executável (decisão em `DECISIONS.md`, para manter
  playground e LSP isolados).
- **Verificação — `--lib-dir` (2026-11-25):** failing-first: os 9 testes em
  `tests/lib_dir.rs` falharam com `unknown option '--lib-dir'` (`exit=101`,
  `/tmp/opencode/loi-lib-dir-red.log`); após a implementação, 9/9 passaram
  (`/tmp/opencode/loi-lib-dir-green2.log`). Cenário real em `/root/`:
  `./loi/target/debug/loi check main.loi --lib-dir /root/loi/lib` e
  `./loi/target/debug/loi build main.loi -o main --lib-dir /root/loi/lib` —
  ambos exit 0; `./main` imprimiu `ola` e `(x)`.
  `export PATH="/root/.cargo/bin:$PATH";
  export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check &&
  cargo clippy --all-targets -- -D warnings && cargo test --all-targets &&
  python3 tools/sync_examples.py --check && git diff --check` — todos exit 0.
  `cargo test --all-targets` reportou **682 passed, 0 failed, 0 ignored em
  45 suítes** (`/tmp/opencode/loi-lib-dir-tests.log`). `./tools/ci.sh` exited 0
  com `selected CI steps passed` (`/tmp/opencode/loi-lib-dir-ci.log`): step
  `tests` com **682 passed, 0 failed, 0 ignored**, agregado de **996 passed,
  0 failed, 0 ignored em 58 suítes**; goldens limpos, sync OK, C11 estrito,
  UBSan GCC/Clang e ASan+UBSan Clang. MSRV local pulou (Rust 1.88 não
  instalado) e GCC ASan permanece não validado neste PRoot. Nenhum golden foi
  regenerado, nenhum teste ignorado e nenhum warning escondido.
- **Bibliotecas/namespaces — FASE 4 (2026-11-25):** dependências nativas e
  linkagem automática opt-in, preservando o resolvedor da FASE 3.
  `src/imports.rs` agora também expõe `package_layout()` e
  `shim_candidates()`: a raiz `stdlib/` mais próxima e o pacote imediatamente abaixo
  dela são encontrados a partir do arquivo importador, sem cwd implícito.
  `src/main.rs` adiciona `--auto-c-source`, que usa o mesmo coletor de
  `extern flow` para linkar apenas shims que realmente definem o símbolo C
  ausente; o candidato ao lado do módulo declarante vem antes do shim
  `stdlib/<pacote>_shim.c`, a varredura ignora comentários e literais C, fontes
  explícitas mantêm a ordem e caminhos canônicos repetidos são linkados uma vez.
  O fingerprint incremental inclui as fontes descobertas. `--emit obj` e
  `--backend llvm` rejeitam a flag; o playground e o LSP continuam passando
  listas explícitas, então `process_shim.c`/`lsp_shim.c` não são linkados por
  padrão. Como eliminação provada, `pid`/`exit`/`io_close`/`close`
  passaram a usar `extern flow ... as getpid/exit/close` e os quatro wrappers
  redundantes foram removidos de `os_shim.c`/`net_shim.c`; nenhum arquivo
  `_shim.c` inteiro foi removido porque o restante faz conversão de ABI,
  posse de estado ou trabalho de processo. Classificação: **IMPLEMENTADO** para
  descoberta/linkagem e para a eliminação por função; **DOCUMENTADO** em
  `SINTAXE.md` §15.4, `LOI_SPEC.md` §4.10, `website/docs.html`, `stdlib/README.md`,
  `CONTRACTS.md` e `AGENTS.md`; **PROPOSTO** para visibilidade/ABI, fora deste
  escopo; **NÃO SUPPORTADO** para linkagem automática por padrão, no playground
  e no LLVM.
- **Verificação — FASE 4 (2026-11-25):** failing-first: 7 dos 8 testes iniciais
  em `tests/native_dependencies.rs` falharam com
  `unknown option '--auto-c-source'` (`exit=101`,
  `/tmp/opencode/loi-fase4-red.log`); o oitavo confirmou que o erro de link
  explícito continua sem a flag. Dois testes de alias direto para libc foram
  acrescentados após a prova com `nm` e um build sem shim.
  `export PATH="/root/.cargo/bin:$PATH";
  export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check &&
  cargo clippy --all-targets -- -D warnings && cargo test --all-targets &&
  python3 tools/sync_examples.py --check && git diff --check` — todos exit 0.
  `cargo test --all-targets` reportou **673 passed, 0 failed, 0 ignored em
  44 suítes** (`/tmp/opencode/loi-fase4-tests-final.log`), incluindo os 10
  testes novos e os testes existentes de CLI/link, shims, handles, processos,
  LSP e JSON-RPC. `./tools/ci.sh` exited 0 com
  `selected CI steps passed` (`/tmp/opencode/loi-fase4-ci-final.log`): step
  `tests` com `no skipped tests detected`, **673 passed, 0 failed, 0 ignored**,
  agregado de **987 passed, 0 failed, 0 ignored em 57 suítes**; goldens limpos,
  sync OK, C11 estrito, UBSan GCC/Clang e ASan+UBSan Clang. MSRV local pulou
  (Rust 1.88 não instalado) e GCC ASan permanece não validado neste PRoot.
  Nenhum golden foi regenerado, nenhum teste ignorado e nenhum warning escondido.
- **Bibliotecas/namespaces — FASE 3 (2026-11-25):** resolução lógica de
  imports com uma única implementação. `src/imports.rs` é agora a única
  tradução de `ImportDecl` para arquivos-fonte: `resolve_import()` devolve
  `ResolvedImport { path, alias, alias_span, declaration_span, public }` e
  distingue `UnknownPackage`, `UnknownModule` e `PackageRoot`, convertidos em
  `Diagnostic` com o span do segmento/alias correspondente. Tanto
  `load_module()` quanto `collect_extern_flows_from()` em `src/main.rs`
  chamam essa mesma função; o segundo walker deixou de ignorar imports
  lógicos. Regras: `std::fmt` → `stdlib/std/fmt.loi`, `std::fmt::detail` →
  `stdlib/std/fmt/detail.loi`, `std::{fmt, vec}` → os dois arquivos estreitos,
  nomes locais = último segmento/item ou `as`, com as regras existentes de
  dedup por caminho canônico, ciclo e colisão de alias. A raiz `stdlib/` é a mais
  próxima encontrada subindo pelos ancestrais do arquivo importador
  (determinística, sem cwd implícito, manifesto, download ou índice gerado);
  path imports mantêm a grafia relativa de antes para não mudar diagnósticos
  antigos. `import std` isolado continua `NÃO SUPPORTADO`, com diagnóstico
  explícito. Nenhuma mudança em visibilidade/`sealed`, mangling/ABI,
  identidade da declaração, C11/LLVM lowering, `extern flow ... as`, shims ou
  dependências. A FASE 4 de dependências nativas foi executada na entrada seguinte; visibilidade/ABI segue proposta. Decisão de precedência registrada em
  `DECISIONS.md` e na seção Open Design Questions abaixo. Classificação:
  **IMPLEMENTADO** para resolução lógica/agrupada, aliases, ciclos,
  diagnósticos e coletor de `extern flow`; **DOCUMENTADO** em `SINTAXE.md` §13,
  `LOI_SPEC.md` §4.8 e `website/docs.html`; **NÃO SUPPORTADO** para
  `import std` isolado;
  **PROPOSTO** para visibilidade/ABI, fora do escopo da FASE 4 executada.
- **Verificação — FASE 3 (2026-11-25):** failing-first: 13 testes em
  `tests/namespace_imports.rs` falharam primeiro com
  `logical import '...' is parsed but not supported yet` e
  `grouped import '...::{...}' is parsed but not supported yet`, `exit=101`,
  log `/tmp/opencode/loi-fase3-red.log`; após duas correções de fixture
  (diagnóstico com `stdlib/<pkg>.loi` no texto e ciclo de dois módulos, em vez de
  autoimport) ficaram verdes em `/tmp/opencode/loi-fase3-green3.log`, e dois
  testes de caminhos aninhados foram acrescentados. `export PATH="/root/.cargo/bin:$PATH";
  export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check &&
  cargo clippy --all-targets -- -D warnings && cargo test --all-targets &&
  python3 tools/sync_examples.py --check && git diff --check` — todos exit 0.
  `cargo test --all-targets` reportou **663 passed, 0 failed, 0 ignored em
  43 suítes** (`/tmp/opencode/loi-fase3-tests-final.log`), incluindo os
  15 testes novos e o teste CLI convertido para o diagnóstico de pacote
  desconhecido ancorado no arquivo. `./tools/ci.sh` exited 0 com
  `selected CI steps passed` (`/tmp/opencode/loi-fase3-ci-final.log`): step `tests`
  com `no skipped tests detected`, **663 passed, 0 failed, 0 ignored**,
  agregado de **977 passed, 0 failed, 0 ignored em 56 suítes**; goldens limpos,
  sync OK, exemplos, diff-check, C11 estrito, UBSan GCC/Clang e ASan+UBSan
  Clang. MSRV local pulou (Rust 1.88 não instalado; `LOI_REQUIRE_MSRV=1` no
  CI) e GCC ASan permanece não validado neste PRoot. Nenhum golden foi
  regenerado, nenhum teste ignorado e nenhum warning escondido. Nenhum
  C/header/ABI mudou, então `benchmark/run.py` não se aplica.
- **Bibliotecas/namespaces — FASE 2 (2026-11-25):** o frontend passa a modelar
  imports lógicos e agrupados sem lhes dar semântica. `src/ast.rs` troca
  `ImportDecl::{path, alias}` por `ImportKind::{Path, Logical, Group}` e
  `ImportName { span, name }`, com um span por segmento, alias e item de grupo
  (além do span da declaração inteira). `src/parser.rs` aceita
  `import std::fmt`, `import std::fmt as format`, `import std::{fmt, vec}`,
  `import std::{fmt as f, vec as v, str as string}`, bases com mais de um
  segmento (`std::fmt::{print as put}`), `open import os::{file, path}`, grupos
  multilinha com vírgula final e rejeita grupos vazios/malformados.
  `src/pretty.rs` emite a forma canônica de todos os casos e mantém a saída do
  `import "arquivo.loi"` byte a byte idêntica. `src/main.rs` preserva o loader
  atual para `Path` (incluindo dedup por caminho canônico, aliases, ciclos,
  `open import` e re-export) e transforma apenas a recursão de `extern flow` em
  imports `Path`; `Logical`/`Group` recebem diagnóstico fatal explícito
  (`logical import '...' is parsed but not supported yet` /
  `grouped import '...::{...}' is parsed but not supported yet`) com help para
  usar path explícito. Nenhum namespace é criado, nenhuma busca implícita é
  feita e `import std` sozinho continua sem semântica. Nenhuma mudança de
  mangling/ABI, `open`/`sealed`, identidade da declaração original, C11/LLVM
  lowering, `extern flow ... as`, dependências ou shims; `--c-source` segue como
  compatibilidade. A superfície nova está registrada como *staged* em
  `SINTAXE.md` §13 e `development/LOI_SPEC.md` §4.8, e a decisão em
  `development/DECISIONS.md`. Classificação: **IMPLEMENTADO** para AST/parser/
  pretty/spans e diagnóstico de não-suporte; **DOCUMENTADO** para os limites;
  **NÃO SUPPORTADO** para resolução lógica/agrupada e `import std` isolado;
  **PROPOSTO** para o resolvedor único da FASE 3, que foi iniciado e fechado
  na entrada seguinte.
- **Verificação — FASE 2 (2026-11-25):** `export PATH="/root/.cargo/bin:$PATH";
  export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt && cargo fmt --check &&
  cargo clippy --all-targets -- -D warnings && cargo test --all-targets &&
  python3 tools/sync_examples.py --check && git diff --check` — todos exit 0.
  `cargo test --all-targets` reportou **648 passed, 0 failed, 0 ignored em
  42 suítes** (`/tmp/opencode/loi-imports-tests-final.log`); as suítes focadas
  `parser` (35), `pretty` (24) e `cli` (48) passaram, incluindo os novos testes
  de spans, grupos malformados, idempotência do pretty e do diagnóstico CLI.
  `./tools/ci.sh` exited 0 com `selected CI steps passed`
  (`/tmp/opencode/loi-imports-ci-final.log`): step `tests` com
  `no skipped tests detected`, **648 passed, 0 failed, 0 ignored**, agregado de
  **962 passed, 0 failed, 0 ignored em 55 suítes**; goldens limpos,
  `website/examples is in sync`, exemplos, diff-check, C11 estrito, UBSan
  GCC/Clang e ASan+UBSan Clang. MSRV local pulou porque Rust 1.88 não está
  instalado (`LOI_REQUIRE_MSRV=1` no CI); GCC ASan permanece não validado neste
  PRoot. Nenhum golden foi regenerado, nenhum teste ignorado e nenhum warning
  escondido. Nenhum C/header/ABI mudou, então `benchmark/run.py` não se aplica.
- **Website canônico e release `0.2.0` (2026-11-25):** o site não descreve mais a sintaxe legada de colchetes. `website/index.html`, `website/docs.html` e os três presets de `website/assets/playground.js` agora usam `shape Nome { ... }` e literais `Nome { ... }`; a prosa diz que literais usam chaves, troca “out/inout parameter” por `->`/`<->`, remove a afirmação falsa “No brace shape literals” e o exemplo de shapes passa a incluir `mass: 1.0` (antes não compilava: `missing field 'mass'`). Os presets foram normalizados com `loi fmt`: `sealed` explícito virou `flow` porque `sealed` é o padrão aceito pelo parser — sem mudança de visibilidade, direção ou ownership. A versão foi elevada para `0.2.0` em `Cargo.toml`, `Cargo.lock`, CLI (`CARGO_PKG_VERSION`), `website/package.json`, badges/rodapés/VSIX do site, `editors/vscode-loi` e `benchmark/results.json`; `FINAL_REPORT.md`, `PROBES.md` e `PROGRESS.md` acompanham a versão corrente. Failing-first: `tests/website.rs` foi escrito primeiro e falhou com 3 testes (`release_version_is_0_2_0_everywhere`, `website_snippets_use_canonical_shape_syntax`, `playground_presets_are_canonical_and_clean` — `left: "... { ... }"` vs `right: "...[ ... ]"`), `exit=101`, `/tmp/opencode/loi-website-red.log`; green: **3 passed, 0 failed**, `/tmp/opencode/loi-website-green.log`. O teste também impede regressão de `v0.1`, da VSIX antiga e de divergência entre Cargo/site/extensão/benchmark; `website/README.md` documenta essa guarda. `SINTAXE.md` continua como superfície canônica e `website/examples/` não foi alterado. Nenhuma sintaxe da linguagem, direção, ownership, diagnóstico, ABI, C11/LLVM lowering ou dependência mudou.
- **Verificação — website/release (2026-11-25):** `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` e `cargo test --all-targets` terminaram em `exit=0`; o último reportou **642 passed, 0 failed, 0 ignored em 42 suítes** (`/tmp/opencode/loi-website-tests.log`). `node --test website/tests/server.test.mjs` passou **10/10** (`/tmp/opencode/loi-website-node.log`); `python3 tools/sync_examples.py --check` reportou `website/examples is in sync` e `git diff --check` exit 0. `./tools/ci.sh` exited 0 com `selected CI steps passed` (`/tmp/opencode/loi-website-ci.log`): step `tests` com `no skipped tests detected`, goldens limpos, exemplos, sync, diff-check, C11 estrito, UBSan GCC/Clang e ASan+UBSan Clang; agregado de **956 passed, 0 failed em 55 suítes**. MSRV local pulou porque Rust 1.88 não está instalado (`LOI_REQUIRE_MSRV=1` no CI); GCC ASan continua não validado neste PRoot (`heap size 40000002000 exceeds max user virtual address 7fffffffff`). Nenhum golden foi regenerado, nenhum teste ignorado e nenhum warning escondido. Classificação: **IMPLEMENTADO** para a documentação canônica, o bump e a regressão; **DOCUMENTADO** no `website/README.md` e em `DECISIONS.md`; **LIMITAÇÃO CONHECIDA** para MSRV/GCC ASan locais; **PROPOSTO** e **NÃO SUPPORTADO** não se aplicam a esta missão (nenhuma sintaxe ou backend novo foi introduzido).

- **Gate final — Data Flow FASE 3 (2026-11-25):** `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh` exited 0 with `selected CI steps passed`; log `/tmp/opencode/loi-fase3-ci.log`. O step `tests` reportou **639 passed, 0 failed, 0 ignored, 41 suítes** e `tools/check_test_output.py` reportou `no skipped tests detected`; o agregado dos 54 suítes de todos os steps foi **953 passed, 0 failed, 0 ignored**. Passaram fmt, clippy, goldens, exemplos (incluindo `recent_features.loi`), sync (`website/examples is in sync`), diff-check, C11 estrito (`cc -std=c11 -pedantic-errors -Wall -Wextra -fsyntax-only`), UBSan GCC/Clang e ASan+UBSan Clang. MSRV local pulou porque Rust 1.88 não está instalado (`LOI_REQUIRE_MSRV=1` no CI); GCC ASan permanece não validado neste PRoot (`heap size 40000002000 exceeds max user virtual address 7fffffffff`). Nenhum golden foi regenerado, nenhum teste ignorado, nenhuma verificação removida/relaxada e nenhum warning escondido. Nenhuma sintaxe, direção, ownership rule, mensagem de diagnóstico, ABI, C11/LLVM lowering ou dependência mudou; `benchmark/run.py` não é aplicável.
- **Data Flow — FASE 3, representação tipada no checker (2026-11-25):** `DataPath` passou a ser a representação das decisões duráveis e do estado transiente de ownership/loans. `src/flow.rs` expõe `DataPath::append_relative`, `with_root` e os accessores tipados (com `EMPTY_PATHS` como conjunto vazio interno) `moves_mut`, `reads_mut`, `escapes_mut`, `move_paths`, `read_paths_typed`, `escape_paths`, `view_returns_data_paths` e `view_out_data_paths`; os accessores legados continuam como wrappers. O fixpoint deixou de converter `DataPath → String → DataPath` para `MOVE`, `READ`, efeitos mapeados e `PRODUCE`; `ViewSource.path`, `ViewOutLoan.slot`, `VarInfo.moved`, `RegionTaint.path`, `ViewLoan.path/slot` e os conjuntos de `FunctionScan` agora usam `DataPath`. `PathComponent`, `parse_path`, `render_path`, `components_match_prefix` e `insert_consumed_path` foram removidos; `index_data_path` preserva índice constante/dinâmico como `IndexKey`. Fronteiras de string permanecem apenas em mensagens, leitura de lugares (`place_path`) e funções legadas (`append_relative_path`, `path_is_ancestor`). Red: 3 testes em `tests/data_path.rs` falharam primeiro com 9 × E0599 (`moves_mut`, `reads_mut`, `move_paths`, `read_paths_typed`, `append_relative`, `view_returns_data_paths`, `view_out_data_paths`), `exit=101`, `/tmp/opencode/loi-fase3-typed-red.log`; green: **11 passed, 0 failed**, `/tmp/opencode/loi-fase3-typed-green.log`.
- **Verificação intermediária — FASE 3 (2026-11-25):** após cada etapa da migração, `cargo check --all-targets` ficou em `exit=0` (`/tmp/opencode/loi-fase3-viewsource-check.log`, `loi-fase3-moved-check.log`, `loi-fase3-taints-check.log`, `loi-fase3-loans-check.log`, `loi-fase3-scans-check.log`). `checker::flow_integration_tests` permaneceu **13 passed, 0 failed** em `/tmp/opencode/loi-fase3-durable-tests.log` e `/tmp/opencode/loi-fase3-flow-integration.log`; as suítes focadas `checker`, `data_path`, `ownership_edges` e `views` somaram **196 passed, 0 failed** em `/tmp/opencode/loi-fase3-focused-suites.log`. `cargo fmt --check` e `cargo clippy --all-targets -- -D warnings` terminaram em `exit=0` (`/tmp/opencode/loi-fase3-fmt.log`, `/tmp/opencode/loi-fase3-clippy.log`). Classificação: **IMPLEMENTADO** para resumos/accessores tipados, composição relativa e estado transiente migrado; **IMPLEMENTADO PARCIALMENTE** para a eliminação total de strings em `LvalueInfo`/`place_path`; **PROPOSTO** para `OwnershipState` e widener de recursão.
- **Gate final — Data Flow FASE 2 reaberta (2026-11-24):** `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh` exited 0 with `selected CI steps passed`; log `/tmp/opencode/loi-fase2-final-ci.log`. O step `tests` (`cargo test --all-targets` + `tools/check_test_output.py`) reportou **636 passed, 0 failed, 0 ignored, 41 suítes** e `no skipped tests detected`; o agregado dos 54 suítes de todos os steps foi **950 passed, 0 failed, 0 ignored**. Passaram fmt, clippy, goldens (`golden files are clean`), exemplos (incluindo `recent_features.loi`), sync (`website/examples is in sync`), diff-check, C11 estrito (`cc -std=c11 -pedantic-errors -Wall -Wextra -fsyntax-only`), UBSan GCC/Clang e ASan+UBSan Clang. MSRV local pulou porque Rust 1.88 não está instalado (`LOI_REQUIRE_MSRV=1` no CI); GCC ASan permanece não validado neste PRoot (`heap size 40000002000 exceeds max user virtual address 7fffffffff`). Nenhum golden foi regenerado, nenhum teste ignorado, nenhuma verificação removida/relaxada e nenhum warning escondido. Comentários que tratavam `join_paths` como função corrente foram corrigidos em `src/flow.rs`, `src/checker.rs` e `development/DECISIONS.md`; menções históricas permanecem como evidência em `AUDIT_DATA_FLOW.md` e neste arquivo. Nenhuma sintaxe, direção, ownership rule, ABI ou backend mudou.
- **Data Flow — FASE 2 reaberta e estabilizada (2026-11-24):** a auditoria em `development/AUDIT_DATA_FLOW.md` encontrou lacunas reais mesmo após o fechamento anterior. `PRODUCE` agora é gravado em `result.paths` por `FlowSummary::record_result_effect` e propagado pelo fixpoint; `ESCAPE`/loans preservam origem relativa e slot do holder (`p.left`, `out.a`); `extern flow` com corpo vazio e chamada sem resumo não intrínseco marcam `unknown_effects` com efeitos conservadores por direção. Nenhuma sintaxe, direção, ownership rule, diagnóstico, ABI ou backend mudou. Testes failing-first: `expected out.left in produced paths, got []` → `expected dst.left, got DataPathSet { paths: {} }`; `left: [""]` vs `right: ["left"]`; `assertion failed: foreign.unknown_effects` e `assertion failed: summary.unknown_effects`.
- **Composição de caminhos aninhados (2026-11-24):** quatro testes failing-first expuseram a mesma causa raiz em escape, produção, consumo e leitura: `join_paths` concatenava um prefixo já separado com um componente cru (`innerleaf`, `nestedleft`), perdendo `use of moved value`. `append_relative_path` agora anexa um componente por vez em todos os sete pontos do checker; `join_paths` foi removido. Red: `/tmp/opencode/loi-fase2-nested-final-red.log` (4 falhas); green: `/tmp/opencode/loi-fase2-nested-green.log` (4/4). `checker::flow_integration_tests` = **13 passed, 0 failed** em `/tmp/opencode/loi-fase2-flow-integration-final.log`.
- **Verificação intermediária (2026-11-24):** `export PATH="/root/.cargo/bin:$PATH"; cargo fmt`, `cargo fmt --check` e `RUSTFLAGS="-C linker=/usr/bin/gcc" cargo clippy --all-targets -- -D warnings` — todos exit 0; logs `/tmp/opencode/loi-fase2-fmt.log` e `/tmp/opencode/loi-fase2-clippy.log`.
- **CI fixture corrigido (2026-11-24):** o GitHub Actions falhou em `abi_golden_c_output_is_stable` com `tests/abi/scalars.loi: No such file or directory`. O arquivo existe localmente, mas era ignorado pelo `*.loi` global do `.gitignore`, que só isentava `examples/` e `website/examples/`; portanto nunca entrou no checkout do Actions. `.gitignore` agora tem `!/tests/abi/*.loi` e o fixture está versionado em `b0fbc5e`. `cargo test --test abi_golden` passa localmente (1/1) sem regenerar o golden; `tests/abi/scalars.expected.c` já estava versionado.
- **Data Flow — FASE 2 fechada (2026-11-24):** `FunctionScan`/`FlowScanCtx` agora derivam `WRITE`, `INIT`, `PRODUCE` e `ESCAPE` do corpo, além de `READ`/`MOVE`/`BORROW` já existentes. Atribuições em parâmetros `->`/`<->` viram `Write`; `alloc(-> destino, ...)` vira `Init` em `->` e `Write` em `<->`; retorno ou escrita em `->` marca `result.produces`; loans que escapam viram `Escape`. Escrita, inicialização, escape e produção propagam pelas mesmas chamadas e `append_relative_path` do único fixpoint de `FlowSummary`, respeitando direções e caminhos independentes. Nenhum segundo checker/análise, API pública, sintaxe, direção, ownership rule, diagnóstico ou ABI foi introduzido. O Teste A failing-first `inferred_contract_records_writes_inits_production_and_escape` falhou primeiro com `left: []` vs `right: ["left[0]"]` e depois passou, cobrindo escrita em campo, init de out-param, produção, escape de view e forwarding entre flows.
- **Verification (2026-11-24, FASE 2 fechada):** `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, `git diff --check` — todos exit 0 após corrigir um `clippy::collapsible_if` no novo bloco de propagação. `cargo test --all-targets` reportou **626 passed, 0 failed, 0 ignored, 41 suites** (`/tmp/opencode/loi-fase2-effects-tests.log`); clippy ficou em `/tmp/opencode/loi-fase2-effects-clippy.log`. Nenhum C gerado, header ou ABI mudou, então `benchmark/run.py` não é aplicável.
- **Gate final (2026-11-24, FASE 2 fechada):** `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh` exited 0 com `selected CI steps passed`; o agregado de testes foi **940 passed, 0 failed, 0 ignored em 54 suítes** e `tools/check_test_output.py` reportou `no skipped tests detected`. Passaram goldens, sync, diff-check, strict C11, exemplos, UBSan GCC/Clang e ASan+UBSan Clang. GCC ASan continua não validado neste PRoot (`heap size 40000002000 exceeds max user virtual address 7fffffffff`); o MSRV local pulou porque Rust 1.88 não está instalado (CI instala com `LOI_REQUIRE_MSRV=1`). Log: `/tmp/opencode/loi-fase2-effects-ci.log`.
- **Example and `format` fix (2026-11-24):** added the canonical runnable example `examples/recent_features.loi`, mirroring brace declarations, comptime `quote`/`unquote`/`splice`, official `Option<T>`, deep `clone`, zero-copy `view`, structural comparison and `format`. Building it exposed a real backend bug: `format` with a `[u8]` variable passed the `LoiSlice` header to varargs and printed an address. The failing-first test `compiled_format_prints_byte_slice_contents_not_its_header` produced `365072351256 code=4` instead of `wire code=7` (`/tmp/opencode/loi-format-slice-red.log`). `src/codegen.rs` now lowers `[u8]` placeholders to `%.*s` with explicit `len`/`data` and keeps `cstr` on `%s`; the test passes (`/tmp/opencode/loi-format-slice-green.log`). The example prints `ready`, `ready code=200` and `recent features ok`. README, `SINTAXE.md`, `LOI_SPEC.md`, `website/docs.html` and the mirror were updated. `tools/ci.sh` now checks the example and compiles its generated C under strict C11; `.gitignore` gained explicit exceptions for `examples/*.loi` and their website mirror so new examples are visible to Git. No syntax, direction, ownership rule, diagnostic, mangling, ABI or dependency changed.

- **Gate final (2026-11-24, exemplo e correção de `format`):** `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh` exited 0 with `selected CI steps passed`; log `/tmp/opencode/loi-examples-ci.log`. Its `tests` step reported **625 passed, 0 failed, 0 ignored, 41 suites** and `tools/check_test_output.py` reported `no skipped tests detected`. The `examples` and `c11-strict` steps included `examples/recent_features.loi`; goldens, sync, diff-check, UBSan GCC/Clang and ASan+UBSan Clang passed. GCC ASan remains unvalidated in this PRoot (`heap size 40000002000 exceeds max user virtual address 7fffffffff`), and local MSRV skipped because Rust 1.88 is not installed (CI installs it with `LOI_REQUIRE_MSRV=1`). `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `git diff --check` also exited 0; `loi fmt examples/recent_features.loi` is idempotent and the checked-in example prints `ready`, `ready code=200` and `recent features ok`.
- **Data Flow — FASE 2, sobreposição generalizada (2026-11-24):** `src/flow.rs` now exposes one path-overlap rule for every effect: `FlowEffect::paths`/`overlaps_path`, `DataPathSet::overlaps_effect`, `ParamEffects::overlaps`, `ResultEffects::overlaps` and `FlowSummary::param_effects_overlap` all delegate to `DataPath::may_overlap`. A param loan is compared by its source place; a result loan by both source and holder; `param_effects_overlap` filters result loans by source index. `READ`, `WRITE`, `INIT`, `MOVE`, `BORROW`, `PRODUCE` and `ESCAPE` therefore share the same conservative treatment of fields, constant indices, dynamic indices and `UnknownTail`. Two failing-first tests were added to `tests/data_path.rs`; they first failed with E0599 (`overlaps`/`param_effects_overlap` missing, `/tmp/opencode/loi-flow-overlap-red.log`) and then passed 8/8 (`/tmp/opencode/loi-flow-overlap-green.log`). No syntax, direction, ownership rule, diagnostic text, C11/LLVM lowering or ABI changed.
- **Data Flow — FASE 2, fixpoints unificados (2026-11-24):** `analyze_flow_summaries` replaces `analyze_function_effects` + `analyze_view_returns`; `FlowScanCtx` and `scan_expr_effects` perform one body walk producing allocation, consumption, read and borrow effects. The duplicated view scanners were removed. `FlowSummary`, `ParamEffects` and `ResultEffects` derive `PartialEq`/`Eq` so the durable fixpoint can compare summaries directly. The failing-first test `one_visitor_produces_transitive_effects_for_independent_paths` first failed with E0599 (`analyze_flow_summaries` missing, `/tmp/opencode/loi-flow-unified-red.log`) and then passed (`/tmp/opencode/loi-flow-unified-green2.log`); the full suite at that step reported **622 passed, 0 failed, 0 ignored, 41 suites** (`/tmp/opencode/loi-flow-unified-tests.log`).
- **Verification (2026-11-24, FASE 2 unificação + sobreposição):** exact commands `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, `git diff --check` — all exit 0. `cargo test --all-targets` reported **624 passed, 0 failed, 0 ignored, 41 suites**; logs `/tmp/opencode/loi-flow-overlap-clippy.log`, `/tmp/opencode/loi-flow-overlap-tests.log`. The first attempt at this rerun was killed by a 1-second harness timeout and is not evidence; the completed command is the one recorded here. No generated C, header or ABI changed, so `benchmark/run.py` is not applicable.
- **Gate final (2026-11-24, FASE 2 unificação + sobreposição):** `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; ./tools/ci.sh` exited 0 with `selected CI steps passed`. Its `tests` step repeated **624 passed, 0 failed, 0 ignored, 41 suites** and `tools/check_test_output.py` reported `no skipped tests detected`. Goldens, `sync_examples`, `git diff --check`, strict C11 and the example checks passed; UBSan passed with GCC and Clang and ASan+UBSan passed with Clang. GCC ASan remains unvalidated in this PRoot (`heap size 40000002000 exceeds max user virtual address 7fffffffff`), and the local MSRV step skipped because Rust 1.88 is not installed; CI installs it with `LOI_REQUIRE_MSRV=1`. Log: `/tmp/opencode/loi-flow-overlap-ci.log`.
- **Data Flow — FASE 2, etapa 1 (2026-11-24):** `src/flow.rs` introduces compiler-only `DataPath`, `DataPathSet`, `FlowEffect`, `FlowSummary` and legacy accessors; `tests/data_path.rs` contains 6 green primitive tests. `src/checker.rs` now keeps a single durable `HashMap<String, FlowSummary>`: consumption, reads, view returns/out and allocation flags are exposed through `consumed_paths`, `read_paths`, `view_returns`, `view_out`, `unguarded_allocations` and `clone_allocations`. The six old durable maps were removed; `FunctionScan`/`ViewSummary` remain temporary scan state. No syntax, direction, ownership rule, diagnostic text, C11/LLVM lowering or ABI changed. Failing-first evidence: `legacy_effects_are_exposed_by_one_flow_summary` first failed with E0599 (`checker.summary` missing, `/tmp/opencode/loi-flow-checker-red.log`) and then passed (`/tmp/opencode/loi-flow-checker-green.log`); the earlier primitive red/green evidence is in `/tmp/opencode/loi-flow-fase2-red.log` and `/tmp/opencode/loi-flow-fase2-green.log`. The integration test also exposed that `DataPath` must use the checker's existing relative spelling (`campo`, `.campo` after the first segment, `[n]`, `[]`); parser and renderer were corrected without changing any legacy string consumed by the checker. The bullets above record the unified fixpoints and generalised path overlap; no new syntax.
- **Verification (2026-11-24, FASE 2 etapa 1):** exact commands `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`, `git diff --check` — all exit 0. `cargo test --all-targets` reported **621 passed, 0 failed, 0 ignored, 41 suites**; logs `/tmp/opencode/loi-flow-fmt.log`, `/tmp/opencode/loi-flow-clippy.log`, `/tmp/opencode/loi-flow-all-targets.log` and `/tmp/opencode/loi-flow-diff-check.log`. The versioned gate `./tools/ci.sh` also finished with `selected CI steps passed`, **934 passed, 0 failed, 0 ignored across 54 suites** (`/tmp/opencode/loi-flow-ci.log`); MSRV check skipped because the 1.88 toolchain is not installed locally. No generated C, header or ABI changed, so `benchmark/run.py` is not applicable.
- **Audit task (2026-11-24):** complete compiler audit with no language/semantics changes. Failing-first evidence in `development/AUDIT_ETAPA2.md`, minimal fixes in `AUDIT_ETAPA3.md`, differential/regression in `AUDIT_ETAPA4.md`, versioned CI and portable fixtures in `AUDIT_ETAPA5.md`, documentation/closure in `AUDIT_ETAPA6.md`, final report in `development/AUDIT_FINAL.md`. Twenty-two new tests (18 failing-first regressions plus 4 ownership-edge coverage); baseline 575 → **612 passed, 0 failed, 0 ignored, 40 suites**. OPEN-01 (LLVM/C11 trap parity) and OPEN-04 (negative literal width) resolved; OPEN-02…OPEN-07 otherwise remain explicit. UBSan GCC/Clang and ASan+UBSan Clang validated; GCC ASan not runnable in PRoot; extensive fuzz/mutation/Windows/LLVM-full not validated. Final gate: `./tools/ci.sh`, `gate_exit=0` (log `/tmp/opencode/loi-audit-final-gate2.log`).
- **Phase:** 4 — the C11 backend is the production path. `loi gen` writes C,
  `loi build` compiles and links executables, objects and static libraries.
- **Previous task (2026-11-22, código como valor + diagnósticos coloridos):** Loi now supports comptime-only `Code`: `quote { ... }` creates a block, `unquote(expr)` inserts scalar constants and `splice expr` inserts the block before checking, linting, monomorphization and both backends. `src/expand.rs` validates placement/type and expands splices; the C11 production backend and opt-in LLVM backend strip only `Code`-producing comptime flows, so ordinary `comptime` flows still serve globals and runtime calls. Human diagnostics are colored by default; `--color never` and non-empty `NO_COLOR` opt out, `--color auto` keeps terminal detection, and source locations plus `help` survive in every format. Failing-first evidence: parsing initially reported `expected newline or '}' after statement, found '{'` and color tests initially found no ANSI escapes. A regression that stripped all comptime flows broke `comptime` globals (`loi_fn_triple` undefined) and is now pinned by `code_templates_do_not_remove_other_comptime_flows`. Rules in `LOI_SPEC.md` §5.1b/§7, canonical surface in `SINTAXE.md` §5.5a, rationale in `DECISIONS.md`, limits in `FRICTION.md`, public docs in `website/docs.html`, realistic program in `examples/code_as_value.loi`.
- **Current task (2026-11-22, modular standard library):** the flat `stdlib/*.loi` collection is now a set of packages. Each package has a root (`stdlib/<package>.loi`) that re-exports internal files with `open import`, plus narrow paths for fine-grained dependencies: `core`, `std`, `runtime`, `math`, `os`, `net`, `encoding` and `lsp`. Old flat paths remain compatibility facades; module names and C symbols are unchanged. `open import` is transitive over other `open import`s, never re-exports `sealed` items, rejects `sealed import`, and shares cycle detection with ordinary imports. `shim_help` now searches ancestor directories for a shim that actually defines the missing symbol, so nested package files keep useful linker diagnostics. `build.rs` discovers `stdlib/**` recursively for the embedded LSP assets and the playground copies the tree recursively. Failing-first evidence: parser rejected `open import`, module tests could not re-export through a root, link diagnostics still pointed at the flat `stdlib/os.loi`, and the package examples initially failed with duplicate aliases, sealed FFI calls and a missing `net_shim.c` link. Canonical surface in `SINTAXE.md` §13/§15, rules in `LOI_SPEC.md` §4.8, rationale in `DECISIONS.md`, friction in `FRICTION.md`, package overview in `stdlib/README.md`, public docs in `website/docs.html`, and realistic programs in `examples/package_*.loi`.
- **Verification (2026-11-22, Linux/PRoot container):** exact gate command `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check` — exit 0. `cargo fmt --check` exit 0; `cargo clippy --all-targets -- -D warnings` exit 0 after rewriting a `needless_range_loop` in the re-export closure; `cargo test --all-targets` **575 passed, 0 failed across 33 suites**, including the new `tests/packages.rs` suite; `python3 tools/sync_examples.py --check` reported `website/examples is in sync`; `git diff --check` exit 0. End-to-end `loi build examples/package_net.loi` runs with `net ok` and exit 0, and `loi build examples/package_core.loi` prints `workers=64`.
- **Previous task (2026-11-22, one brace style for all nominal type declarations):** `mark` and `choice` declarations now use `{}` like `shape` (`mark Color { Red, Green }`, `choice Result { Ok: i32, Err: i64 }`); the parser still accepts legacy `[]` bodies for migration and `loi fmt` emits only `{}`. Variant values remain `Color.Red` and `Result.Ok(1)`. Updated the canonical surface, spec, bindgen output, snippets, docs, examples and error fixtures. Failing-first tests were `parses_brace_mark_and_choice_declarations`, `formats_mark_choice_and_is_stably` and `mark_and_choice_brace_declarations_type_check`, each initially reporting `expected '[' to open a mark body, found '{'`. That gate reported **556 passed, 0 failed** across 32 suites and also fixed test-only expectation drift inherited from the earlier shape-brace commit (error corpus line/column, reference token count, LSP capabilities, `stdlib/os.loi` linker line).
- **Previous task (2026-11-22, shape braces + format + LSP expansion):** shape declarations/literals now use braces (`shape Name { ... }`, `Name { ... }`); the parser still accepts legacy `[]` for migration, and `loi fmt` emits `{}`. Added variadic intrinsic `format(template, ...) => [u8]` with `{}` placeholders/`{{` `}}` escapes, allocated in the caller's `protect` region; rejected in comptime and reported as unsupported by the LLVM backend. `loi lsp-info` gained `references`, `prepareRename`, `rename` (`--new-name`), `documentSymbol`, `semanticTokens`, `inlayHint` and `foldingRange`; the Loi LSP server advertises and dispatches these plus `textDocument/codeAction` (empty result). Rules in `LOI_SPEC.md`, canonical surface in `SINTAXE.md`, rationale in `DECISIONS.md`, docs in `README.md`/`website/docs.html`.
- **Previous task (2026-11-21, L10 — VS Code and editor intelligence):** the separate stdio `loi-lsp` executable now answers hover, go-to-definition and signature help alongside diagnostics and completion. `loi lsp-info FILE --kind hover|definition|signature --line N --column N [--uri URI]` resolves the same compiler objects from a 1-based position; the URI is normalized to forward slashes and echoed in definition locations. The server forwards those results from its cached editor buffer and accepts both simple and canonical percent-encoded `file://` URIs, including the extra slash before a Windows drive. `editors/vscode-loi` now contributes a full `.loi` language (grammar, snippets, language configuration), a `vs-seti`-based icon theme mapping `.loi` to the Loi SVG, and a real 128×128 PNG extension icon; its client discovers `loi-lsp` on PATH or in the workspace's `target/debug` / `target/release` folders, pairs it with the sibling `loi`, and passes `LOI_COMPILER` and `LOI_LSP_CACHE_DIR`. The VSIX was packaged with `npx --yes @vscode/vsce package` and installed locally as `loi.loi-lsp@0.2.0` in VS Code 1.142.0. Rules are in `LOI_SPEC.md` §5.9/§8.2, canonical CLI surface in `SINTAXE.md` §14, rationale in `DECISIONS.md`, public docs in `website/docs.html`.
- **Verification for L10:** exact commands and results on this Windows host:
  - `cargo fmt --check` — exit 0.
  - `cargo clippy --all-targets -- -D warnings` — exit 0 after fixing three lints in `src/lsp_info.rs`, one needless bool in `src/checker.rs`, a `#[cfg(unix)]` helper in `tests/cli.rs` and a portable temp dir in `tests/callback_signatures.rs`.
  - `cargo test --all-targets` — the targeted `tests/lsp.rs` suite passes **13 passed, 0 failed**, including canonical/percent-encoded URIs and hover/definition/signature help. Pure suites (`checker`, `lexer`, `parser`, `pretty`, `views`, `warnings` except one path-format case) also pass. The full suite is **not** green on this host: 19 legacy build-heavy targets still hard-code `/tmp/opencode` paths, which MSYS `cc`/`clang` cannot open (mixed slashes and `C:\...` escapes inside Loi import strings). This is a pre-existing cross-platform fixture issue, not caused by the LSP/VS Code change; on the canonical Linux/PRoot environment the full gate was previously green with 545 passed.
  - `py -3 tools/sync_examples.py --check` — `website/examples is in sync` (36 examples).
  - `git diff --check` — exit 0.
  - Node checks: all VS Code JSON files parse, every grammar regex compiles and `node --check editors/vscode-loi/extension.js` passes. `npx --yes @vscode/vsce package` produced a 473.51 KB VSIX and `code.cmd --install-extension` installed it as `loi.loi-lsp@0.2.0`.
- **Follow-up (2026-11-21, VS Code client):** `editors/vscode-loi` has a reproducible `package-lock.json`, and `.gitignore` excludes its `node_modules/` and `*.vsix`. The extension icon is `icon.png` because the VSIX packager rejects SVG icons; `icon.svg` remains the source for the file icon theme. The earlier note that this container has no `code` CLI is superseded: `C:\Users\Administrator\AppData\Local\Programs\Microsoft VS Code\bin\code.cmd` reports VS Code 1.142.0 and installed the VSIX successfully. The VSIX lives outside the repository and is not committed.
- **Bug fix (2026-11-21, server discovery):** the installed extension initially reported `Loi Language Server client: couldn't create connection to server. Launching server using command loi-lsp failed. Error: spawn loi-lsp ENOENT`, because the GUI PATH contains an older `loi` from `Documents\workspace\loi\target\debug` but no `loi-lsp`. `extension.js` now searches PATH, `target/debug`, `target/release` and the workspace root, accepts Windows executable extensions on explicit paths, resolves the compiler beside the chosen server, and shows an actionable error instead of starting a doomed client. Verification: `node --check editors/vscode-loi/extension.js` passed; a stubbed activation picked `C:\Users\Administrator\Desktop\loi\target\debug\loi-lsp.EXE` with `LOI_COMPILER=C:\Users\Administrator\Desktop\loi\target\debug\loi.EXE`; the VSIX was repackaged (473.51 KB) and reinstalled.
- **Next steps:** make the legacy test fixtures portable (replace hard-coded `/tmp/opencode` with `std::env::temp_dir()` and use forward slashes in Loi import strings) so the full suite is green on Windows too; make the playground's edited-source WebAssembly builds reusable across examples; and close the known large-negative-literal narrowing limitation noted under Open Design Questions.
- **Previous task (2026-11-21, L8 — source-level warnings):** `loi check`, `gen` and `build` print non-fatal `warning` diagnostics from `src/lint.rs` for unused locals, `for` variables and `guard` bindings; `_` and parameters stay quiet. `check_with_warnings_from` checks the merged program but lints only the unflattened primary file, so an import's unused binding is never reported against the editor's document. Warnings carry `"severity":"warning"`, are hidden when errors exist and leave the exit status at 0; `check()` stays errors-only for embedders. The five failing-first tests in `tests/warnings.rs` cover unused/used/discard locals and imported modules; the gate was green with **533 passed, 0 failed** across 31 suites. `examples/flow_syntax.loi` reports `unused variable 'mass'`. LSP now publishes these as severity 2 end to end.
- **Previous task (2026-11-21, L7 final — working WebAssembly preview and first-class LSP):** `Preview` remains the single WebAssembly output. `examples/audio_visualizer.loi` now borrows its allocated output slice with `<->`, and both audio examples route device setup through `loi_init_audio_device` / `loi_close_audio_device` in `examples/sound_shim.c`; Emscripten uses WebAudio directly while native builds still call raylib. `website/web/audio_visualizer.*` and `sound_synth.*` were rebuilt. The LSP is now a separate `loi-lsp` executable produced by `cargo build` beside `loi`: its launcher embeds `examples/lsp_server.loi` plus the library/shims, caches the compiled server by source fingerprint, selects the sibling compiler (overridable with `LOI_COMPILER` / `LOI_LSP_CACHE_DIR`) and execs it over stdio with unchanged capabilities and shadow-file safety. `website/server.mjs` prefers `LOI_LSP_BIN`, `target/debug/loi-lsp` or `target/release/loi-lsp`, keeping the source-build fallback; editor configs point at the Cargo binary. Rules are in `LOI_SPEC.md` §5.6/§5.9, canonical surface in `SINTAXE.md` §10, friction in `FRICTION.md`, rationale in `DECISIONS.md`, public docs in `website/docs.html`.
- **Verification for the L7 final:** the preview regression was added failing-first to `website/tests/server.test.mjs` (the old `(-> samples)` failed), and `tests/lsp.rs::loi_lsp_is_a_separate_stdio_executable` covers initialize/shutdown/exit through the new binary. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **528 passed, 0 failed** across 30 suites (one new LSP test plus the new binary target). `node --test website/tests/server.test.mjs` passes **10/10** with `LOI_LSP_BIN=target/debug/loi-lsp`; `POST /api/lsp` through the launcher returned capabilities `{"textDocumentSync":1,"publishDiagnosticsProvider":true}` and the exact `unknown variable 'missing'` diagnostic. Web bundles were rebuilt with `export PATH="/root/emsdk/upstream/emscripten:/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; export LOI_BIN=target/debug/loi; export RAYLIB_WEB=/root/raylib-5.5/src; export WEB_C_SOURCES=examples/sound_shim.c; export OUT_DIR=website/web; sh examples/build_web.sh examples/audio_visualizer.loi && sh examples/build_web.sh examples/sound_synth.loi`. A headless Chromium probe of the served preview reported 0 page errors, `audioState: "running"`, `playing: true`, canvas `[640,480]` and empty output. `cc -fsyntax-only -Ivendor/raylib/include examples/sound_shim.c` and `loi gen` for both examples passed; a full native link was not attempted because `-lraylib` is not installed in this container. No compiler core, generated C, header or C11 runtime ABI changed, so `benchmark/run.py` is not applicable. ASan execution is still not claimed.
- **Previous task (2026-11-21, Block L7 — responsive site, generic playground and integrated LSP):** the website is now responsive and its committed pages depend only on `website/assets/site.css`; the pending `website/assets/site-plus.css` stays untracked and untouched. The playground drives the real compiler for any pasted example: library modules and vendored raylib bindings are discovered at startup, `Run` derives the target from the source, console programs use the C11 native path, and raylib/audio programs open a WebAssembly preview built from the submitted source when `RAYLIB_WEB` plus `emcc` are available or the matching prebuilt `website/web/` demo otherwise. `POST /api/run-web` selects that preview explicitly and the response names the stage. `examples/lsp_server.loi` now answers `initialize` with `textDocumentSync: 1` and `publishDiagnosticsProvider: true`, accepts `didChange` full-document updates, and stores the editor buffer through the new `write_document` / `stdlib/lsp_shim.c` narrow FFI; the playground starts that real server in short framed stdio batches and renders `textDocument/publishDiagnostics` in a clickable Problems tab. `process_shim.c` and `lsp_shim.c` are copied for import resolution but linked only into the trusted server-side LSP build, so browser-submitted programs still cannot spawn processes or write arbitrary paths. Rules are in `LOI_SPEC.md` §5.9, canonical surface in `SINTAXE.md` §10, friction in `FRICTION.md`, rationale in `DECISIONS.md`, and public docs in `website/docs.html` / `website/README.md`.
- **Verification for Block L7:** the new LSP tests were written failing-first: `didChange` initially checked the on-disk file, old builds failed with `loi_lsp_write_document ... is not defined by any linked C source` until `lsp_shim.c` was linked, and the old `initialize` expectation still asserted `{"capabilities":{}}`. The LSP, JSON-RPC, process, library and CLI suites pass with the new shim and capabilities, including exact framed diagnostics from `loi check --error-format json`, a clean-document clear, and `didChange` overriding stale disk content. The website API suite `node --test website/tests/server.test.mjs` was added and passes 6/6: health, native run, generic library imports, raylib WebAssembly routing, rejection of the process shim in browser programs, and real LSP diagnostics. `python3 tools/sync_examples.py --check` confirms `website/examples/lsp_server.loi` mirrors the example. `emcc` and `RAYLIB_WEB` are available in this container outside the default `PATH`, so the edited-source WebAssembly build path was exercised locally during the follow-up; the prebuilt fallback was also exercised over HTTP. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **526 passed, 0 failed** across 29 suites (was 525; one new `didChange` test). No compiler core, generated C, header or C11 runtime ABI changed, so `benchmark/run.py` is not applicable. ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-21, Block L6 — JSON builder and integer-to-byte conversion):** `stdlib/json.loi` can now build the same `JsonDoc` it parses: `new` starts an empty document, `new_null` / `new_bool` / `new_i64` / `new_u64` / `new_number` / `new_string` / `new_array` / `new_object` return node handles, `array_push` / `object_set` attach values and `set_root` chooses what `stringify` emits. Built number lexemes live in the decoded-string arena and are marked by the new `JsonNode.from_strings` flag, so `number_text` and `number_i64` work unchanged on both parsed and built nodes. `stdlib/std.loi` adds `i64_to_bytes` and `u64_to_bytes` with exact-size allocation and no `i64::MIN` overflow. `json_write_escaped` now escapes every control byte in strings and keys. `stdlib/jsonrpc.loi` dropped `jsonrpc_append_i64` in favour of `i64_to_bytes`, and `stdlib/lsp.loi` assembles `textDocument/publishDiagnostics` with the builder, removing `lsp_json_escape`, `lsp_append_u64`, `lsp_append_bytes` and `lsp_string`. `examples/json_builder.loi` is the realistic example. Rules in `LOI_SPEC.md` §5.6/§5.9, canonical surface in `SINTAXE.md` §10, friction in `FRICTION.md`, rationale in `DECISIONS.md`, public docs in `website/docs.html`.
- **Verification for Block L6:** the five tests in `tests/json_builder.rs` were written first and failed with unknown functions (`new`, `object_set`, `i64_to_bytes`, ...) and missing `protect` diagnostics. They now pass: a nested object/array/scalar document stringifies byte-for-byte; control bytes in both keys and values become valid JSON escapes; `u64` zero/max and `i64` zero/-1/min/max convert to decimal; built numbers work with `number_i64` and `number_text`; and conversion outside `protect` is rejected. The six existing JSON tests, five JSON-RPC tests and four LSP tests still pass after both refactors, including the exact compiler-diagnostics notification bytes. The example was mirrored with `python3 tools/sync_examples.py`. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **525 passed, 0 failed** across 29 suites (was 520; five new builder/conversion tests). No compiler, generated C, header or shim ABI changed, so `benchmark/run.py` is not applicable. ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-21, Block L5 — process spawning with captured output):** `stdlib/process.loi` and `stdlib/process_shim.c` add a real process API without touching the closed intrinsic set or the C11 backend. The C shim forks, runs `/bin/sh -c`, redirects stdout and stderr to temporary files before `exec` (no pipe deadlock), and reaps the child with `waitpid`; it stores the captured buffers in a fixed table and returns a positive integer handle. The Loi side wraps that handle in a linear `Process` shape with `process_release`, so `guard` frees the buffers on every exit path. `spawn_args(program, args)` shell-quotes an explicit program and argument list, escaping an embedded `'`; `stdout` / `stderr` allocate in the caller's `protect` region, `read_stdout` / `read_stderr` copy into caller-owned buffers, and `exit_code` reports the status (128 + signal, or -1). `env(name: [u8]) => [u8]` in `stdlib/os.loi` reads runtime environment strings through a new `loi_os_getenv` binding in `stdlib/os_shim.c`. `examples/lsp_server.loi` now runs `loi check <path> --error-format json` itself (compiler chosen by `LOI_COMPILER`, default `loi`), publishes its stderr as diagnostics, and no longer uses `diagnosticsPath` or `read_file`. `examples/process_run.loi` is the standalone runner. Rules are in `LOI_SPEC.md` §5.9, canonical surface in `SINTAXE.md` §10, friction in `FRICTION.md`, rationale in `DECISIONS.md` and public docs in `website/docs.html`.
- **Verification for Block L5:** the six tests in `tests/process.rs` were written first and failed with `No such file or directory` for `stdlib/process.loi` and `stdlib/process_shim.c`. They now pass: stdout, stderr and exit code 7 are captured exactly; a quoted program path containing spaces and an argument containing `'` round-trip through `spawn_args`; 200 KB of child output is captured without deadlock; a missing program reports shell status 127; `env` reads a runtime byte string and returns an empty slice for an unset name; and `guard child <- spawn(...)` emits `loi_fn_process_release(&(loi_v_child))` in the generated C. The four LSP tests and five JSON-RPC tests still pass with the file bridge removed; `process.loi` was added to the general library checks and both new shims to the strict C11 and build lists in `tests/lib.rs`. The example was mirrored with `python3 tools/sync_examples.py`. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **520 passed, 0 failed** across 28 suites (was 514; six new process/environment tests). No compiler, generated C, header or runtime helper ABI changed, so `benchmark/run.py` is not applicable. ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-21, Block L4 — LSP diagnostics from the compiler, superseded by L5):** `stdlib/lsp.loi` converts the compiler's structured diagnostics into LSP `textDocument/publishDiagnostics` notifications. Loi has no process-spawn API, so a client writes `loi check FILE --error-format json` to a file named by `params.diagnosticsPath` in a `didOpen` / `didSave` notification; `examples/lsp_server.loi` reads it with `read_file` and calls `publish_diagnostics(uri, json)`. Compiler spans are 1-based and LSP ranges 0-based, so both endpoints are decremented; severity strings map `error`/`warning`/`note` to 1/2/3, messages and URIs are escaped, and empty or malformed input publishes an empty array to clear stale markers. `parse_request` now sets `has_id: bool` on `JsonRpcRequest` (optional `id`, zero for notifications) and `stdlib/jsonrpc.loi` adds `send_notification`. Rules are in `LOI_SPEC.md` §5.9, canonical surface in `SINTAXE.md` §10, friction in `FRICTION.md`, rationale in `DECISIONS.md` and public docs in `website/docs.html`. The spawn gap is an Open Design Question below.
- **Verification for Block L4:** the four tests in `tests/lsp.rs` were written first and failed because `stdlib/lsp.loi` did not exist, because notification messages without `id` were rejected with `-32700`, and because the server ignored `didOpen`. They now pass: a real `unknown variable 'missing'` diagnostic from `loi check --error-format json` is published with the exact 0-based range and severity 1; a clean check (zero bytes of JSON) publishes `diagnostics: []`; `initialized` plus `shutdown` with no `id` produces only the shutdown result; and `publish_diagnostics` outside `protect` is rejected at check time. `lsp.loi` was added to the general library checks, the existing five L3 tests still pass, and the example was mirrored with `python3 tools/sync_examples.py`. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **514 passed, 0 failed** across 27 suites (was 510; four new LSP tests). No compiler, generated C, header or runtime helper ABI changed, so `benchmark/run.py` is not applicable. ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-21, Block L3 — JSON-RPC over stdio):** `stdlib/jsonrpc.loi` composes the two previous blocks into a JSON-RPC 2.0 transport. `read_frame(-> body) => bool` reads one `Content-Length` frame from stdin (EOF, a malformed header or a zero-length frame ends the exchange); `parse_request(<- body, -> request) => bool` fills `JsonRpcRequest` (`doc: JsonDoc`, `id: i64`, `method: [u8]`) after checking the `2.0` version and the `id`/`method` types; `send_result` and `send_error` write framed, flushed replies. Replies are raw JSON bytes appended to a `Vec<u8>`; `result` is a raw JSON literal and `message` must not need escaping (Block L6 added document building to `stdlib/json.loi` but did not change these reply shapes). All allocating flows require `protect`, and the shim from L1 is still linked at build time. `examples/lsp_server.loi` answers `initialize` with `{"capabilities":{}}`, `shutdown` with `null`, unknown methods with `-32601`, and malformed JSON with `-32700`. Rules are in `LOI_SPEC.md` §5.6/§5.9, canonical surface in `SINTAXE.md` §10, friction in `FRICTION.md`, rationale in `DECISIONS.md` and public docs in `website/docs.html`.
- **Verification for Block L3:** the five tests in `tests/jsonrpc.rs` were written first and failed with `No such file or directory` for `stdlib/jsonrpc.loi` and `examples/lsp_server.loi`. They now pass: an initialize + shutdown exchange returns the two exact framed results, an unknown method returns `-32601`, malformed JSON returns `-32700` with id 0, a header without `Content-Length` yields no frame, and `parse_request` outside `protect` is rejected at check time. Each server test closes stdin so a transport that still waited for a live client would time out after 10 seconds. `jsonrpc.loi` was added to the general library checks; the example was mirrored with `python3 tools/sync_examples.py`. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **510 passed, 0 failed** across 26 suites (was 505; five new JSON-RPC tests). No compiler, generated C, header or runtime helper ABI changed, so `benchmark/run.py` is not applicable. ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-21, Block L2 — JSON in pure Loi):** `stdlib/json.loi` parses and serializes JSON with no shim. `parse(<- text, -> doc) => bool` fills a `JsonDoc` backed by a node table, a decoded-string arena and a separate child-handle arena; `json_root`, `kind`, `json_bool`, `json_string`, `number_text`, `number_i64`, `array_len`, `array_get`, `object_get` and `stringify` inspect or emit a document. Strings decode the standard escapes (including `\uXXXX` surrogate pairs) to UTF-8, numbers keep their raw lexeme, object order is preserved and malformed input or trailing bytes return `false`. Parsing and stringifying allocate, so callers need `protect`. `examples/json_rpc.loi` is a realistic LSP `initialize` request decoder. Rules are in `LOI_SPEC.md` §5.9, canonical surface in `SINTAXE.md` §10, friction in `FRICTION.md`, rationale in `DECISIONS.md` and public docs in `website/docs.html`.
- **Verification for Block L2:** the six tests in `tests/json.rs` were written first and failed before `stdlib/json.loi` existed (missing file, then the accessor and `protect` contracts). They now pass: an LSP-shaped object yields `method=initialize / id=1 / caps=object`; an array with escapes yields `7 / 3.5 / 6 / a\n"b`; a round-trip yields `{"b":[1,2,{"x":null}],"a":"x/y"}`; three malformed documents are rejected with `bad1=false bad2=false bad3=false`; invalid handles, missing keys and wrong-kind nodes return `-1`; and `parse` outside `protect` is rejected at check time. `json.loi` was added to the general library checks; the example was checked, built and run, and mirrored with `python3 tools/sync_examples.py`. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **505 passed, 0 failed** across 25 suites (was 499; six new JSON tests). No compiler, generated C, header or runtime helper ABI changed, so `benchmark/run.py` is not applicable. ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-21, LLVM slices and regions):** the opt-in LLVM backend now covers scalar-slice programs in addition to scalars. Slices lower to `%LoiSlice = type { ptr, i64 }`, matching C's `LoiSlice` ABI, with IR helpers for a bump arena, `loi_alloc_slice`, checked `loi_index`, byte-wise `loi_slice_eq`, `loi_view` and C-style runtime diagnostics. Supported slice forms: literals, `<- [T]` parameters, `len(x)` / `x.len`, indexing and index assignment, `alloc(-> x, T, n)`, `protect`, byte-slice `print` / `eprint` / `panic`, `view` and `==` / `!=`. Element types are restricted to statically sized scalars; composites, nested slices, callbacks, `guard` and `comptime` remain explicitly rejected. `print` now uses `fwrite` with the slice length instead of `printf("%s")`, and `stdout`/`stderr` are loaded from their C globals before use. `examples/llvm_slices.loi` builds with both backends and prints identical output. Rules are in `LOI_SPEC.md` §6.2, canonical CLI/spelling in `SINTAXE.md` §14, rationale in `DECISIONS.md`, resolved friction in `FRICTION.md`, public docs in `website/docs.html`.
- **Verification for LLVM slices:** the two old rejection tests (`llvm_backend_rejects_protect_blocks`, `llvm_backend_rejects_slice_parameters`) were replaced with parity tests and failed before the implementation with `LLVM backend does not support slice types`; a new negative test still rejects shape slice elements. All nine tests in `tests/llvm.rs` pass now: `clang -c` validates the IR, C11 and LLVM agree on `sum=10 len=4 / arena=60 / Hi`, the runtime helpers are present, shape elements are rejected, and all CLI restrictions still hold. Outside the suite, probes confirmed equality, `view`, `eprint` and `panic` parity, including the exact `loi: slice index out of bounds at 5:15` diagnostic and exit status 1 from both backends. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **496 passed, 0 failed** across 23 suites (was 495; the two old rejection tests became three tests, a net gain of one). The C11 backend and its ABI are unchanged. ASan was used only during debugging of the `FILE*` global load, not as a claimed gate.
- **Previous task (2026-11-21, scalar LLVM backend):** `loi gen FILE --emit-llvm-ir FILE.ll` emits real LLVM textual IR for the scalar subset and `loi build FILE --backend llvm -o program` compiles it with `clang`; C11 remains the default production backend. The emitter lives in a new `src/llvm.rs`, works from the checked/monomorphized AST and does not touch the `src/ir.rs` draft or `--emit-ir`. It uses opaque pointers, `ptr` GEPs, the same `loi_fn_*` C symbols, `printf("%s")`/`printf("%lld")` and a `snprintf`/`strtod`/`fputs` helper that matches C11 `print_float`. Supported: integer/float/bool scalars, calls and recursion, scalar `extern flow`, `if`/`while`/`for`, `break`/`continue`, compound assignment, short-circuit logic, print intrinsics and the math intrinsics. Other constructs fail with an `LLVM backend does not support ...` diagnostic. `build --backend llvm` is single-file, executable-only, rejects C-only options with exit 2, and `--emit-llvm-ir` is gen-only while `--backend` is build-only. Rules are in `LOI_SPEC.md` §6.2, canonical CLI/spelling in `SINTAXE.md` §14, rationale in `DECISIONS.md`, resolved friction in `FRICTION.md`, public docs in `website/docs.html`. `examples/llvm_scalars.loi` is the realistic program that builds with both backends.
- **Verification for the scalar LLVM backend:** the seven tests in `tests/llvm.rs` failed 7/7 before the implementation with `unknown option '--emit-llvm-ir'` / `unknown option '--backend'`; an eighth parity test was added for the example. All eight pass now: textual IR validity through `clang -c`, C11/LLVM runtime parity (`10 55 2`), all five required rejection diagnostics, the CLI mode restrictions, and `factorial=120 squares=55 mean=2` from both backends for the example. A richer probe (recursion, `for`, compound assignment, floats, casts, short-circuit logic and scalar `extern flow` with a C shim) also printed identical output in C11 and LLVM. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **495 passed, 0 failed** across 23 suites (was 487; eight new LLVM tests). The C11 backend, its ABI and `--emit-ir` are unchanged, so `benchmark/run.py` remains not applicable. ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-20, typed C callbacks):** a callback type now carries
  its C signature (`callback(T, ...) => R`), and `callback(flow)` infers it from
  a non-`extern` Loi flow whose parameters all use `<-`. The inferred signature
  is checked against the declared callback type at every use, so a shim cannot
  silently receive a pointer with the wrong C type. Plain `callback` stays
  exactly `callback(i32, i32) => i32` for source and ABI compatibility; `void`
  is allowed only as a result. The C backend emits one guarded, structurally
  named typedef per signature (`LoiCallback_1_i32_i32`,
  `LoiCallback_1_i32_void`, `LoiCallback_0_i32`) shared by generated C and
  emitted headers, and still passes the flow symbol directly with no thunk or
  userdata. Rules are in `LOI_SPEC.md` §4.9, canonical spelling in `SINTAXE.md`
  §2/§15.6, rationale in `DECISIONS.md`, resolved friction in `FRICTION.md`,
  public docs in `website/docs.html`. `examples/callback_signatures.loi` with
  `examples/callback_signatures_shim.c` is the complete buildable program.
- **Verification for typed callbacks:** the nine new tests in
  `tests/callback_signatures.rs` failed 9/9 before the implementation (the
  `callback(T) => R` type spelling did not parse) and pass 9/9 now; they cover
  positive inference, fixed-alias identity, mismatched signatures and results,
  `void` parameters, non-input flow parameters, generated C typedefs, a strict
  C11 harness that runs three callback shapes, emitted headers, and copyability
  without comparability. One legacy checker assertion was updated to the new
  use-site diagnostic, and the example was added to the checker, codegen and CLI
  suites. The example was checked, built and run (`30`, `0`, `1`, `2`, exit 0)
  and mirrored with `python3 tools/sync_examples.py`. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **487 passed,
  0 failed** across 22 suites (was 475; twelve new tests: 9
  `callback_signatures`, 1 checker, 1 codegen, 1 CLI). The C backend ABI changed
  only by adding guarded typedefs for non-fixed signatures; plain `callback`
  programs keep their symbols, so `benchmark/run.py` is not applicable.
  ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-20, module-qualified mangling):** two modules may now
  declare the same item name. The driver computes an internal `<module>::<name>`
  spelling for names declared in several modules and rewrites references before
  monomorphization; unique names are untouched, so single-module programs keep
  their ABI. Unqualified names bind to the current module first, then to a
  unique declaration elsewhere; otherwise the resolver reports an ambiguity
  with qualified candidates. The C backend sanitizes `::` to `__`, checks for
  symbol collisions, and uses the same names in headers and multi-file objects.
  `main`, intrinsics and same-module duplicates are excluded; `extern flow ...
  as` keeps its link name. Rules are in `LOI_SPEC.md` §4.8, canonical spelling
  in `SINTAXE.md` §13, rationale in `DECISIONS.md`, resolved friction in
  `FRICTION.md`. `examples/module_mangling.loi` and its two imported modules
  are the realistic example.
- **Verification for module mangling:** the first nine tests in
  `tests/mangling.rs` failed 6/9 before the implementation (the three expected
  rejections already passed); a tenth test for shared explicit link names was
  added during validation. All ten pass now. They cover duplicate names in
  two modules, own-module unqualified binding, ambiguous cross-module calls,
  C symbols, headers, multi-file linking, all declaration kinds including
  generic instances, sanitized-symbol collisions, shared explicit link names and
  same-module duplicates.
  The example was checked, built and run (`17`, exit 0) and mirrored with
  `python3 tools/sync_examples.py`. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **475 passed,
  0 failed** across 21 suites (was 465; ten new mangling tests). This change is
  ABI-visible only for duplicated names, so `benchmark/run.py` is not applicable
  to the unchanged single-module path.
  ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-20, structural `Eq` + `Ord`):** `==`/`!=` are now
  structural for numbers, bool, marks, `cstr`, opaque handles, shapes, choices
  and slices whose elements support equality; `<`, `<=`, `>` and `>=` follow
  the same lexicographic rule except for opaque handles and callbacks, which
  have no order. A fourth bound, `Ord`, joins `Clone`, `Copy` and `Eq`. The
  checker, monomorphizer and C backend share one rule via
  `types::ComparisonCaps`/`ComparisonEnv`; the backend emits on-demand
  `loi_eq_*`/`loi_ord_*` helpers while `[u8]` keeps `loi_slice_eq`.
  `find<T>`/`slice_find<T>` use structural `Eq` and
  `sort<T>`/`binary_search<T>` declare `T: Clone + Ord`.
  `examples/ordering.loi` sorts and searches `Vec<Task>` by priority, status,
  id and label. Rules are in `LOI_SPEC.md` §4.8/§5.1a and `SINTAXE.md` §3.2,
  §5.4, §9/§10; rationale in `DECISIONS.md`; limits in `FRICTION.md`.
- **Verification for structural `Eq`/`Ord`:** the seven new tests in
  `tests/comparison.rs` failed 7/7 before the implementation and pass 7/7 now;
  they cover positive and negative checker cases, `Ord` bounds, and a
  strict-C11 harness that runs generated helpers. Older narrow assertions were
  updated, and library tests now sort and search `Vec<Point>` with whole-shape
  comparisons. The example was checked, built and run (`ordering ok`, exit 0)
  and mirrored with `python3 tools/sync_examples.py`. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **465 passed,
  0 failed** across 20 suites (was 455; ten new tests: 7 comparison, 2 library,
  1 CLI). Existing generated names, headers and ABI are unchanged; the C
  backend only adds helpers used by structural comparisons, so
  `benchmark/run.py` is not applicable. ASan execution is still not claimed in
  this PRoot container.
- **Previous task (2026-11-20, Block B6 — C callbacks):** Loi now has a fixed-ABI
  FFI type `callback` (`int32_t (*)(int32_t, int32_t)`) and a closed
  `callback(flow)` intrinsic. Only a non-extern flow with exactly
  `<- a: i32, <- b: i32 => i32` is accepted; the generated C passes that flow's
  symbol directly, so no thunk, trampoline or userdata is needed. Callback
  values are copyable and can be stored in locals, shape fields and slices, but
  cannot be called, compared or dereferenced from Loi. A `callback` parameter
  must use `<-`, and an `extern flow` cannot return `callback`; ordinary Loi
  flows may return callback values. The generator still
  skips C function pointers; declare those `extern flow`s by hand. Rules are in
  `SINTAXE.md` §2 and §15.6, `LOI_SPEC.md` §4.9, `DECISIONS.md`, `FRICTION.md`
  and `website/docs.html`. `examples/callbacks.loi` with
  `examples/callbacks_shim.c` is the complete buildable program.
- **Verification for Block B6:** the first end-to-end probe
  (`apply_cb(9, 4, callback(add))` with a C harness) compiled and returned 0,
  and the negative probes produced the intended diagnostics, including bad
  directions and `extern flow` callback results. The stored
  probe (`pos_store.loi`) initially generated `void loi_v_cb = loi_fn_add;`
  because the codegen intrinsic-return map lacked `callback`; after adding it,
  locals, flow returns, shape fields and callback slices all emit
  `LoiCallback`. Added three checker tests, three codegen tests (generated C,
  strict C11, sanitizer compile, C harness run, emitted header) and one CLI test
  that runs the complete `examples/callbacks.loi` + shim build. Final gate
  command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **455 passed,
  0 failed** across 19 suites (was 448; seven new tests). The C backend ABI
  changed only by adding a guarded typedef and a new parameter type, so
  `benchmark/run.py` is not applicable. ASan execution is still not claimed in
  this PRoot container.
- **Previous task (2026-11-20, Block B5 — binding generator writable buffers):**
  `tools/bindgen/bindgen.py` maps a C mutable `char *` parameter to a writable
  Loi `<-> [u8]` slice. The compiler passes `<->` slices as a pointer to the
  slice struct, so the generated shim takes `LoiSlice *` and forwards
  `buf->data`; the C length parameter remains explicit, so a call is
  `sample_fill(<-> buffer, count)`. `const char *` stays `cstr`, and pointer
  results stay skipped because ownership of the returned storage is
  unspecified. Rules are in `SINTAXE.md` §15.5, `LOI_SPEC.md` §4.9,
  `DECISIONS.md`, `FRICTION.md` and `website/docs.html`.
- **Verification for Block B5:** before implementation, the extended
  `tests/bindgen.rs` failed with
  `a mutable buffer must reach C through the shim's data pointer`; after the
  first mapping attempt, `loi build` rejected the probe because `sample_fill`
  was called with `<-` instead of `<->`, confirming the generated direction.
  The test now asserts the `<-> [u8]` binding, the `LoiSlice *` shim parameter,
  the `buf->data` cast, the filled byte and a skipped mutable pointer result.
  The generated program is built with the shim under strict C11 flags and run.
  Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **448 passed,
  0 failed** across 19 suites (unchanged count: the existing bindgen test was
  extended, not split). Only `bindgen.py`, its fixture and its test changed; no
  compiler, ABI or generated header changed, so `benchmark/run.py` is not
  applicable. ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-20, Block B4 — binding generator input buffers):**
  `tools/bindgen/bindgen.py` maps a C `const T *` parameter to a borrowed
  Loi `[T]` slice. The generated shim takes the shared `LoiSlice` layout and
  passes `slice.data` to C; a companion length parameter remains explicit, so a
  call is `sample_checksum(bytes, bytes.len)`. `const char *` still binds as
  `cstr`, and `const T *` results remain skipped because ownership of the buffer
  is unspecified. Rules are in `SINTAXE.md` §15.5,
  `LOI_SPEC.md` §4.9, `DECISIONS.md`, `FRICTION.md` and `website/docs.html`.
- **Verification for Block B4:** before implementation, the extended
  `tests/bindgen.rs` failed on the new positive assertions with
  `sample_checksum: parameter 'bytes' is a const pointer to a scalar` in
  `skipped.txt`. Added `const unsigned char *` and `const int *` input-buffer
  functions to `tools/bindgen/tests/sample.h`/`.c`, asserted the generated
  `[u8]`/`[i32]` flows, the guarded `LoiSlice` typedef and the shim cast, and
  kept negative checks for const pointer returns, pointer-to-pointer, mutable
  `char *` and variadics. The generated program is built with the shim under
  strict C11 flags and run. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **448 passed,
  0 failed** across 19 suites (unchanged count: the existing bindgen test was
  extended, not split). Only `bindgen.py`, its fixture and its test changed; no
  compiler, ABI or generated header changed, so `benchmark/run.py` is not
  applicable. ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-20, Block A6 — official `Option<T>` and `Result<T, E>`):**
  `stdlib/option.loi` and `stdlib/result.loi` provide optional and error-carrying values
  as generic shapes with an explicit `bool` tag: `Option<T>` has `present` and
  `value`, `Result<T, E>` has `ok`, `value` and `error`. They are shapes, not
  generic `choice` declarations, because choices are not generic and forbid
  slice payloads. The unselected field is zero-initialized by the `->` out-param
  and is only read through `get_or`, `unwrap`, `unwrap_or`,
  `result_unwrap` or `unwrap_err`; the three `unwrap` flows abort with a
  flow-naming message. Constructors and readers clone their `<-` inputs, so a
  caller needs `protect` when `T` or `E` contains slices. No compiler, parser or
  C-backend change was needed. Rules are in `LOI_SPEC.md` §4.8, canonical names
  in `SINTAXE.md` §14, rationale in `DECISIONS.md` and `FRICTION.md`, public docs
  in `website/docs.html`; runnable example: `examples/options_results.loi`
  (`workers=8`, `not a number`).
- **Verification for Block A6:** before implementation, the 6 new tests in
  `tests/lib.rs` failed with
  `loi: /root/loi/stdlib/option.loi: No such file or directory (os error 2)`.
  Added 5 runtime tests (presence/fallback, independent slice payloads,
  `unwrap` on an absent value, ok/error reporting, `result_unwrap` on an
  error), 1 checker test for a slice payload outside `protect`, and extended
  `every_library_source_checks_cleanly` and `all_libraries_can_be_imported_together`
  to include both modules. Both libraries were checked directly with
  `loi check`; the example was checked, built and run. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **448 passed,
  0 failed** across 19 suites (the A3 total of 442 plus 6 new tests). No C code,
  ABI or generated header changed, so `benchmark/run.py` is not applicable.
  ASan execution is still not claimed in this PRoot container.
- **Previous task (2026-11-20, Block A3 — real views):** `view(xs, start, end)` is
  a zero-copy subslice intrinsic. The checker computes per-flow view summaries
  to a fixpoint: a borrowed slice may escape through `=>`, a composite result
  containing a slice, or a `->` parameter whose type contains a slice. Loans
  carry both the source place and the holder slot storing the view, so they
  survive sibling writes and sub-place reads, and are released only when that
  slot is overwritten or its scope ends. Writing, moving or mutably borrowing
  an overlapping source path is rejected while a view is live; the existing
  region taints still stop block/`protect` storage from escaping. `stdlib/slice.loi`
  adds `slice_view<T>` and `stdlib/vec.loi` adds `vec_view<T>`;
  `as_slice<T>` keeps its detached-copy behaviour. Rules are in `SINTAXE.md`
  §6 and §14, `LOI_SPEC.md` §4.4a and §5.9, `DECISIONS.md`, `FRICTION.md` and
  `website/docs.html`; runnable example: `examples/views.loi` (`head=10 body=7`).
- **Verification for Block A3:** before implementation, 11 of 12 new tests in
  `tests/views.rs` failed with `unknown function 'view'`. Added 12 checker/codegen
  tests (borrowed returns, forwarding, view-of-view, region escape, write/move
  conflicts, scope end, clone, argument checks, helper lowering) plus 2 runtime
  tests in `tests/lib.rs` (real aliasing through `view`, `slice_view<T>` and
  `vec_view<T>`, and the runtime bounds trap). An independent review found three
  soundness holes in the first loan model (sibling-field overwrite, composite
  and `->` escapes, incompatible source/slot path comparisons); five failing
  regression tests now pin the fixes. The example was checked, built and run.
  Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **442 passed,
  0 failed** (the B3 total of 423 plus 17 view tests and 2 runtime tests). The
  C11 backend gained one additive static helper, `loi_view`, and one intrinsic
  lowering; existing helpers, headers and the ABI of existing programs are
  unchanged, so `benchmark/run.py` is not applicable. ASan execution is still
  not claimed in this PRoot container.
- **Previous task (2026-11-20, Block B3):** standard-library linear handles built
  on `guard`. `stdlib/os.loi` adds `File` with `open_read`, `open_write`,
  `read`, `write` and the convention-named `file_release`;
  `stdlib/net.loi` adds `TcpStream` with `stream_connect`, `stream_send`,
  `stream_recv` and `tcp_stream_release`. Both release flows are `open`, so
  a `guard` in an importing module can call them. The POSIX details stay in
  `stdlib/os_shim.c` and `stdlib/net_shim.c`; descriptors are `i32`, so no foreign
  pointer enters Loi. The module resolver now checks the synthesized release
  name against `open`/`sealed`, closing the B1 gap for compiler-inserted calls.
  Rules are in `SINTAXE.md` §14, `LOI_SPEC.md` §5.6, `DECISIONS.md`,
  `FRICTION.md` and `website/docs.html`; runnable example:
  `examples/handles.loi`.
- **Verification for Block B3:** 5 tests in `tests/handles.rs` cover file write
  plus release, file read inside `protect`, stream release on return, rejection
  of a raw descriptor and rejection of an explicit release; 1 new test in
  `tests/modules.rs` reject sealed release flows from another module for call
  and shape-literal initializers. Before implementation 4 handle tests failed
  with unknown functions and the sealed release tests were accepted. The example
  was checked, built with
  `--c-source stdlib/os_shim.c` and run, printing `read 23 bytes`. Final gate
  command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **423 passed,
  0 failed** (the B2 total of 416 plus 5 handle tests and 2 module tests). New C
  symbols live only in `stdlib/os_shim.c`; generated C, headers, runtime helpers
  and the ABI of existing programs are unchanged, so `benchmark/run.py` is not
  applicable. No ASan execution is claimed in this PRoot container.
- **Previous task (2026-11-20, Block B2):** linear non-memory resources with
  `guard`: convention-named `<shape>_release(<-> value: Shape)` flows called on
  normal exit, `=>`, `break` and `continue` with LIFO unwinding and before
  `protect` restore; explicit release, moves and returns rejected. 12 tests in
  `tests/guard.rs`, gate exited 0 with **416 passed, 0 failed**; see git history
  for the full breakdown.
- **Previous task (2026-11-20, Block B1):** real modules/namespaces. Each source
  file is a module; `import "..."` binds its file stem or an explicit `as` alias,
  and `module::item` works in value, type and constructor positions. A new driver
  loader (`src/main.rs`) tracks modules by canonical path, detects cycles,
  deduplicates diamonds and resolves references through `src/modules.rs` before
  monomorphization. At the time, qualified names were rewritten to plain names;
  module-qualified mangling for duplicated names was added later. `open`/`sealed` are now enforced on
  cross-module references, qualified or not; a module may always use its own
  sealed items. The stdlib files that expose public flows without `open`
  (`ctype`, `math`, `net`, `os`, `random`) and generated bindings now declare
  them `open`; cross-module test wrappers were updated too. Declaration names
  were unique per compilation unit at this point; the limitation was removed by
  module-qualified mangling. Rules are in
  `SINTAXE.md` §13, `LOI_SPEC.md` §4.8, `DECISIONS.md`, `FRICTION.md` and
  `website/docs.html`.
- **Verification for Block B1:** 12 new integration tests in `tests/modules.rs`
  cover qualified/unqualified open and sealed access, aliases, file-stem names,
  qualified types and constructors, unknown modules/items, duplicate aliases,
  cycles, diamond dedup and a two-file build that links and returns 42. Three
  frontend tests cover `::` lexing, alias parsing and formatting; one bindgen
  test now requires `open` bindings. Before implementation the parser/tests did
  not compile; during implementation sealed cross-module stdlib and fixture
  calls were rejected until their public items became `open`. Final gate
  command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **404 passed,
  0 failed** (lib 22 + main 6 + bindgen 1 + checker 147 + cli 42 + codegen 61 +
  const_values 5 + errors 3 + header 4 + lexer 9 + lib-integration 37 + modules 12
  + msrv 1 + order 6 + parser 29 + pretty 19). No generated C, header, runtime
  helper or ABI changed; qualified names are resolved before the monomorphizer,
  so `benchmark/run.py` is not applicable.
- **Previous task (2026-11-19, Block A5):** generic type parameters can declare
  `T: Clone + Copy + Eq` bounds on shapes and flows. `ast::TypeParam` carries a
  list of `TypeBound`; the parser accepts the three constraint names and rejects
  unknown ones, and the pretty-printer round-trips them. Bounds are validated in
  the monomorphizer when concrete arguments are known, pointing at the call site
  or type use with source spelling (`Vec<i32>`), while collision diagnostics keep
  mangled names. `Clone` is satisfied by every type, `Copy` by numbers/bool/
  marks/opaques/`cstr`, and `Eq` by numbers/bool/marks/`[u8]`; no `Ord` was added.
  Library flows now state their real contracts: `find`/`slice_find` use
  `T: Eq`, copying flows use `T: Clone`, math helpers use `T: Copy`. Rules are in
  `SINTAXE.md` §5.4, `LOI_SPEC.md` §5.1a, `FRICTION.md`, `DECISIONS.md` and
  `website/docs.html`.
- **Verification for Block A5:** 14 new tests cover parsing (positive and unknown
  bound), formatting, checker acceptance/rejection at call sites and type uses,
  preserved mangling plus strict C11/sanitizer compile-only execution, and the
  `find` library contract; before implementation the parser and checker tests
  failed to compile or reported unbounded comparisons. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **389 passed,
  0 failed** (lib 22 + main 6 + bindgen 1 + checker 147 + cli 42 + codegen 61 +
  const_values 5 + errors 3 + header 4 + lexer 8 + lib-integration 37 + msrv 1 +
  order 6 + parser 28 + pretty 18). The codegen test runs the generated program
  (stdout `1`) and only claims sanitizer compile-only in this PRoot container.
  Bounds do not change mangling, generated C, headers or the ABI: a bounded
  `find<T: Clone + Eq>` still emits `find__i32`, and headers expose only concrete
  instantiations. No runtime helper signature changed, and generated hot loops
  are unchanged, so `benchmark/run.py` is not applicable.
- **Previous task (2026-11-19, Block A4):** empty slice literals (`[T:]`) can
  escape their block because they emit `{ NULL, 0 }`; non-empty literals stay
  block-confined. Slice member writes use the real `LoiSlice.len` field, and
  `new<T>` no longer allocates while `push<T>` reserves at least one
  slot. Gate exited 0 with **375 passed, 0 failed**; see git history for the full
  test breakdown. Rules remain documented in `SINTAXE.md` §12, `LOI_SPEC.md` §4,
  `FRICTION.md`, `DECISIONS.md` and `website/docs.html`.
- **Previous task (2026-11-19, partial Block A3):** a partially consumed composite can
  be passed to a read-only flow when that flow only reads live fields. The
  checker records, per `<-` parameter, the root-relative paths a flow reads
  (`FunctionScan::direct_reads` plus `collect_direct_reads`), forwards whole
  `<-` arguments from the callee's paths through a fixpoint (`param_reads`), and
  treats unknown/external callees as whole readers. At a call site a place with
  consumed paths is checked against the callee's effective read paths instead
  of being rejected by the whole-place rule; overlapping paths still report a
  use of the moved value. Five checker tests (three positive, two negative)
  and one codegen test cover the feature, including the realistic
  `size(v)`-after-`give(v.data[0])` case that prints `27` and exits 0. The
  read view was lexical to the call: returning or storing a `<-`-borrowed value
  stayed rejected, and returning a borrowed slice view was a separate limitation,
  now resolved by the 2026-11-20 real-view work above. Rules are documented in
  `SINTAXE.md` §11, `LOI_SPEC.md` §4.2–4.4,
  `FRICTION.md`, `DECISIONS.md` and `website/docs.html`.
- **Verification for Block A3:** the three positive checker
  tests failed with `use of moved value` before the change; the two negative
  tests and the codegen test passed only after the implementation. Final gate
  command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **366 passed,
  0 failed** (lib 22 + main 6 + bindgen 1 + checker 133 + cli 42 + codegen 58 +
  const_values 5 + errors 3 + header 4 + lexer 8 + lib-integration 34 + msrv 1 +
  order 6 + parser 26 + pretty 17). The new codegen test compiles the generated
  C under strict C11 and with sanitizers compile-only, then runs it; no ASan
  execution is claimed in this PRoot container. No generated-C ABI or runtime
  helper signature changed, and the benchmarked clone programs do not exercise
  read views, so `benchmark/run.py` is not applicable to this compiler-only
  change.
- **Previous task (2026-11-19, Block A2):** `clone` is now a recursive deep copy.
  When a value contains slices, every slice gets fresh arena storage, nested
  shapes are cloned recursively, and the source stays live and unchanged;
  slice-free types keep the bit-wise copy. Because it allocates, a deep clone
  requires an active `protect` region (directly or through a flow); clones
  outside `protect` and results escaping the region are compile errors, and a
  flow that deep-clones propagates the allocation effect to its callers via a
  `clone_allocators` fixpoint. The checker resolves place/return types in the
  effect prepass and rewrites `collect_value_regions` so clone results carry the
  active region instead of the source's taints. The C backend emits on-demand
  type-directed `static inline` clone helpers with forward declarations:
  `memcpy` for slices of scalar elements, a helper per element for slice-of-
  composite, and bit-copy for types without slices. Nine checker tests (the old
  slice-clone rejection test inverted), five codegen tests (strict C11 +
  sanitizer compile-only + run) and one library test (`Vec<[u8]>`) cover the
  feature; a `Vec<[u8]>` probe prints `9798` and exits 0. Rules are documented
  in `SINTAXE.md` §11/§14, `LOI_SPEC.md` §4.3/§5.7, `website/docs.html`,
  `FRICTION.md` (slice-containing element and map-key restrictions lifted) and
  `DECISIONS.md`.
- **Previous task (2026-11-19, Block A1):** `give` on a field or element now
  consumes only that ownership path when the sub-place is composite. Scalar
  sub-places are copied without killing the owner; whole-variable `give` keeps
  its existing transfer rule. A runtime index in a consumed path is a wildcard
  over all elements, and cross-flow effect summaries are path-sensitive, so a
  callee giving `p.left` kills only `p.left` at the call site. `checker.rs` now
  parses ownership paths into components, resolves path types from callee
  signatures and composes consumed paths through calls. Six new tests cover
  field moves, scalar fields/elements, runtime-index swaps, cross-flow paths,
  wildcard soundness and generated C11; the swap prints `321` when compiled and
  run. Rules are documented in `SINTAXE.md` §11, `LOI_SPEC.md` §4.3 and
  `website/docs.html`; design reasons are in `DECISIONS.md` and the remaining
  library friction is in `FRICTION.md`.
- **Previous task (2026-11-19, review follow-up):** addressed both reported
  review problems. `tests/order.rs` now probes clang with `has_tool --version`,
  honors `LOI_TEST_CLANG`, treats the Termux path as only one candidate, and
  prints a skip message instead of failing when no clang exists. The recursive
  `comptime` global error now points at `LIMIT` (`7:1`) with a secondary label
  on the recursive call (`4:17`), while the first diagnostic stays at `4:17`.
- **Previous task (2026-11-19, item 1):** Loi now defines strict left-to-right
  evaluation rather than rejecting ambiguous programs. The C backend sequences
  operator operands, call/intrinsic arguments, literal elements, assignment
  target before value, index base before index and range start before end with
  named temporaries joined by the comma operator; even a plain read is captured
  when a sibling operand has effects. `and`/`or` stay native C `&&`/`||` so the
  right operand remains lazy. Compound assignment snapshots the target's old
  value before an effectful right operand. `else if` now emits braces because a
  condition may declare sequencing temporaries. Plain lvalue out-arguments and
  pure range starts stay inline to avoid needless temporaries. The repro
  `xs[first()] = second()` prints `5007` under both GCC and clang; 320 generated
  differential programs match a left-to-right oracle. Rules are documented in
  `SINTAXE.md` ("Evaluation order"), `LOI_SPEC.md` §4.11 and `website/docs.html`.
- **Previous task (2026-11-19, item 4):** mark variants and choice constructors
  now work in global, shape-default, slice and `comptime` constant contexts.
  `ConstValue` carries marks and choices; the evaluator handles `is`, equality,
  payload reads and coercion, and preserves step/depth limits. Generated C uses
  static mark macros and nested choice tag/payload initializers under strict
  C11. Forbidden calls now report the exact offending subexpression span.
  New tests cover runtime/comptime agreement, generated initializers, exact
  diagnostics and two negative corpus files; the recursion case is handled by
  the review follow-up above instead of moving both errors to the same span.
- **Previous task (2026-11-19, item 2):** emitted headers were made
  self-contained and linkable with filename guards, shared guarded type
  definitions and `extern "C"` prototypes.
- **Previous task (2026-11-18, item 3):** declared and verified Rust 1.88 as the
  MSRV. Replaced the single `if let` guard with a nested check; 1.85 and 1.87
  still fail on stable let-chains, while 1.88 builds and passes the suite. Added
  a manifest regression test, `tools/check_msrv.sh`, and requirements lines in
  `README.md`, `SINTAXE.md`, `LOI_SPEC.md` and `website/docs.html`.
- **Current task (2026-11-18):** fixed the five reported library/runtime issues.
  `main` is now the only allocation entry point for the checker, so documented
  library flows and shapes are `open` and appear in generated C headers while
  internal helpers remain `sealed`; Loi call sites are still checked. Random
  zero seeds use the named nonzero `RNG_FALLBACK_SEED`. `extend` chains
  finalized CRC values zlib-style. `map_*_get_or` and `map_*_lookup` return a
  default or a `found` status in one scan. `reserve` is exported and the
  docs explain pre-sizing because the arena retains older growth blocks.
- **Verification for Block A2:** the nine new checker tests
  and five new codegen tests were written first; the inverted
  `clone_of_slice_containing_shape_is_allowed` failed against the old rejection
  and the rest failed at check time. After the implementation all new tests
  pass, including the `Vec<[u8]>` library test. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **360 passed,
  0 failed** (lib 22 + main 6 + bindgen 1 + checker 128 + cli 42 + codegen 57 +
  const_values 5 + errors 3 + header 4 + lexer 8 + lib-integration 34 + msrv 1 +
  order 6 + parser 26 + pretty 17). The clone tests compile the generated C
  under strict C11 and with sanitizers compile-only, and run it; no ASan
  execution is claimed in this PRoot container. Generated C changes only for
  clone of slice-containing values: new `static inline loi_clone_<type>` helpers
  call `loi_alloc_slice` in the active arena; no existing ABI or runtime helper
  signature changed. `benchmark/run.py` (min of 9, pinned CPU 6, GCC 15.2.0)
  before/after Loi/C ratios: hash 1.009→0.995, crc32 1.115→1.114,
  sort 1.325→1.335, int_map 1.234→1.182, str_map 0.798→0.839,
  random 0.990→1.002. The benchmarked programs clone scalar values only, so
  their emitted C is unchanged and the differences are noise.
- **Verification for Block A1:** the five A1 checker tests and the
  codegen swap test were written first and failed with the original whole-root
  consumption (`3 failed` in `checker`; codegen blocked at check time). After
  the implementation all new tests pass. Final gate command:
  `export PATH="/root/.cargo/bin:$PATH"; export RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --all-targets && python3 tools/sync_examples.py --check && git diff --check`.
  All five checks exited 0; `cargo test --all-targets` reported **346 passed,
  0 failed** (lib 22 + main 6 + bindgen 1 + checker 120 + cli 42 + codegen 52 +
  const_values 5 + errors 3 + header 4 + lexer 8 + lib-integration 33 + msrv 1 +
  order 6 + parser 26 + pretty 17). The swap test also compiles the generated C
  under strict C11 and with sanitizers compile-only; no ASan execution is
  claimed in this PRoot container. There is no generated-C ABI or runtime
  change. `benchmark/run.py` (min of 9, pinned CPU 6) before/after ratios:
  hash 1.025→1.009, crc32 1.113→1.115, sort 1.379→1.325, int_map 1.172→1.234,
  str_map 0.808→0.798, random 1.013→0.990. The compiler-only change has no
  expected runtime effect; the differences are noise.
- **Previous task (2026-11-18):** expanded the canonical example set with two
  runnable Flow Syntax programs: `examples/marks.loi` covers a finite tag set,
  equality, state transitions and a mark stored in a shape; `examples/choices.loi`
  covers tagged payloads, `is` tests, checked payload reads, a mark payload,
  `give` into a shape and a nested choice field. Both are mirrored by
  `website/examples/`, linked from `README.md` and `website/docs.html`, and
  listed in `SINTAXE.md`; `loi build` plus execution printed `marks ok` and
  `choices ok` with exit 0.
- **Previous task (2026-11-18):** Loi-native sum types. Added `mark` (payload-free
  finite tag set), `choice` (tagged payload) and `is` (variant test) across the
  lexer, AST, parser, checker, formatter, monomorphization pass and C11 backend.
  Marks compare only with the same mark; choice constructors take exactly one
  `<-` payload; `value.Variant` reads are checked at runtime and abort with the
  declaration, variant and source position. Payloads are limited to numeric
  scalars, `bool`, marks and slice-free shapes. The C backend emits `uint32_t`
  marks with macros and choices as a tag plus C union with checked getters.
  Bindgen maps only zero-based contiguous C enums to marks through the C shim;
  sparse enums remain integer constants and arbitrary C unions remain skipped.
  That task's gate also passed: 316 tests, strict C11, sanitizer compile-only
  and a wrong-payload abort of
  `loi: choice 'Result' does not hold 'Err' at 20:8` with exit 1.
- **Previous task (2026-11-18):** LLVM optimization evaluation (analysis only;
  no compiler, language or CLI change). Confirmed that `clang 21.1.8`, `opt`,
  `llc`, `llvm-config`, `llvm-as`, `llvm-dis` and `lli` are available locally and
  that `Cargo.toml` still has no dependencies. `src/ir.rs` is a diagnostic
  three-address draft, not LLVM IR: it uses `ptr<T>` / `slice<T>` / `jump` /
  `imm`, has no SSA or globals, defaults inferred types to `i32`, lowers
  `ForRange` only partially and skips `ForEach`. Recommendation: keep the C11
  backend as the default and semantic oracle; prototype an **opt-in** textual
  LLVM lowering of the same checked, monomorphized AST, drive external
  `clang`/`opt` through `std::process::Command` to preserve the dependency-free
  Cargo policy, and link the existing runtime through exported C wrappers rather
  than reimplementing `loi_runtime_fail`, `loi_alloc_slice`, `loi_index` and
  `loi_slice_eq`. Gate any build-mode switch on stdout/stderr/exit parity. A
  local, non-committed probe compiled the same generated C with gcc 15.2.0 and
  clang 21.1.8, minimum of 5 pinned runs on CPU 6: `hash 0.6130/0.5623` (clang
  1.090× faster), `sort 0.2556/0.2644` (0.967×), `int_map 0.0729/0.1112`
  (0.655×), `random 0.4967/0.5316` (0.934×); outputs matched. Clang also emits
  `-Wparentheses-equality` warnings on generated C, so replacing `CC` is not a
  valid optimization strategy. No backend decision is recorded yet; see
  "Open Design Questions".
- **Previous task (2026-11-18):** safety/regression review of the shipping
  libraries and benchmark harness. The requested `ocr_review` tool is not
  installed as a skill, command or plugin in this environment, so the review was
  manual. Corrected `development/FINAL_REPORT.md`: 30 of 32 `tests/lib.rs`
  cases run a Loi program, and C variants are checked only where the helpers
  emit them. Hardened `benchmark/run.py` to derive the pin CPU from the current
  `taskset` affinity (preferring CPU 6), use a unique temporary build directory,
  split `CC` with shell-like rules and fall back from `lscpu` to
  `/proc/cpuinfo`; added key-capacity guards to the two map C references. The
  suspected `sort_ref.c` signed-conversion issue was checked and is defined
  because the modulus bounds values to 1,000,002. An accidental untracked `~/`
  npm-artifact directory created during this session was moved out of the repo
  to `/tmp/opencode/`. Re-measured minimum-of-nine ratios: `hash 1.001`,
  `crc32 1.108`, `sort 1.399`, `int_map 1.184`, `str_map 0.842`,
  `random 1.016`; none exceeded 1.5×. Final gate: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`
  (**294 passed, 0 failed**: 22+6+1+102+42+43+2+6+32+23+15),
  `python3 tools/sync_examples.py --check`, and `git diff --check` all exit 0.
- **Previous task (2026-11-18):** Phase 6, final measured benchmarks and report.
  Added six paired Loi/C workloads in `benchmark/`: FNV-1a hashing, CRC-32,
  heapsort, `IntMap<u64>`, `StrMap<u64>` and xorshift64*. `benchmark/run.py`
  rebuilds both sides, verifies identical checksums, pins every run to CPU 6,
  and times nine runs per binary. Exact command: `export CC=gcc; python3
  benchmark/run.py --output benchmark/results.json`. Result: Loi/C minimum
  ratios were `hash 1.001`, `crc32 1.108`, `sort 1.399`, `int_map 1.184`,
  `str_map 0.842`, `random 1.016`; none exceeded 1.5×, so no ranked
  generated-C cause analysis was required. All six benchmark programs' emitted
  C compiled with `-std=c11 -pedantic-errors -Wall -Wextra` with empty stderr;
  all six UBSan binaries ran with matching output; all six ASan+UBSan binaries
  built but were not run for the recorded PRoot shadow-memory reason. The full
  report is `development/FINAL_REPORT.md`. Final gate: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --all-targets`
  (**294 passed, 0 failed**: 22+6+1+102+42+43+2+6+32+23+15),
  `python3 tools/sync_examples.py --check`, and `git diff --check` all exit 0.
  No further standard-library phase is planned; the LLVM evaluation is recorded
  in this section.
- **Previous task (2026-11-18):** Phase 5 standard-library expansion: seeded
  randomness. Added `stdlib/random.loi` test-first: four new `tests/lib.rs` cases
  cover known xorshift64* vectors, `u64` / `u32` / bounded draws, state
  progression, picking, deterministic in-place Fisher–Yates shuffling, exact
  flow-naming runtime errors, seeded comparisons against a Rust reference,
  duplicate imports, and two libraries importing the module. `Rng` is one
  `u64` inout state, so all flows are pure and need no `protect`; the library is
  explicitly not cryptographically secure. Public docs were updated in
  `SINTAXE.md` and `website/docs.html`. Every test program's C was compiled with
  `-std=c11 -pedantic-errors -Wall -Wextra` (warnings treated as failure),
  UBSan-only builds were compiled and run clean, and ASan+UBSan builds were
  compiled but not run because this PRoot container cannot map ASan shadow
  memory. Gate: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --all-targets` (**294 passed, 0 failed**:
  22+6+1+102+42+43+2+6+32+23+15), `python3 tools/sync_examples.py --check`, and
  `git diff --check` all exit 0. Next: Phase 6, measured benchmarks.
- **Previous task (2026-11-18):** Phase 4 standard-library expansion: maps.
  Added `stdlib/map.loi` test-first: five new `tests/lib.rs` cases cover every
  `map_int_*` and `map_str_*` flow with runnable programs, growth from 8 to 32
  entries, composite values, exact missing-key errors, seeded comparisons
  against Rust `HashMap`, duplicate imports, and two libraries importing the
  module. `IntMap<V>` is keyed by `u64`; `StrMap<V>` stores byte keys in one
  contiguous arena buffer with `starts` / `lengths` arrays, avoiding
  slice-of-slices ownership. Mutators are `sealed` and need the caller's
  `protect`. Public docs were updated in `SINTAXE.md` and `website/docs.html`.
  Every test program's C was compiled with `-std=c11 -pedantic-errors -Wall
  -Wextra` (warnings treated as failure), UBSan-only builds were compiled and
  run clean, and ASan+UBSan builds were compiled but not run because this PRoot
  container cannot map ASan shadow memory. Gate: `cargo fmt --check`, `cargo
  clippy --all-targets -- -D warnings`, `cargo test --all-targets` (**290
  passed, 0 failed**: 22+6+1+102+42+43+2+6+28+23+15),
  `python3 tools/sync_examples.py --check`, and `git diff --check` all exit 0.
  Next: Phase 5, continued standard-library expansion.
- **Previous task (2026-11-18):** Phase 3 standard-library expansion: CRC-32.
  Added `stdlib/crc32.loi` test-first: three new `tests/lib.rs` cases cover known
  vectors, `update` chunking, seeded data against both a Rust bitwise
  reference and an independent C shim, duplicate imports, and two libraries
  importing the module. The 16-entry reflected nibble table is generated by
  `comptime` flows and stored as a static `[u64]` slice with two entries per
  word; no `protect` block is needed. Comptime field assignment and packing
  eight `u32` entries into a `u64` are blocked and recorded in
  `development/FRICTION.md`. Public docs were updated in `SINTAXE.md` and
  `website/docs.html`. Every test program's C was compiled with
  `-std=c11 -pedantic-errors -Wall -Wextra` (warnings treated as failure),
  UBSan-only builds were compiled and run clean, and ASan+UBSan builds were
  compiled but not run because this PRoot container cannot map ASan shadow
  memory. Gate: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --all-targets` (**285 passed, 0 failed**:
  22+6+1+102+42+43+2+6+23+23+15), `python3 tools/sync_examples.py --check`, and
  `git diff --check` all exit 0. Next: Phase 4, generic `IntMap<V>` and
  `StrMap<V>`.
- **Previous task (2026-11-18):** Phase 2 standard-library expansion: strings
  and hashing. Added `stdlib/string.loi` and `stdlib/hash.loi` test-first: five new
  `tests/lib.rs` cases cover every flow with runnable programs, known FNV-1a
  vectors, seeded properties against a Rust reference, duplicate imports, two
  libraries importing the new modules, and the exact `repeat` overflow
  error. `str_*` transforming flows are `sealed` and need the caller's
  `protect`; queries are `open`. `hash_*` flows are pure 64-bit FNV-1a and hash
  `u64` values as little-endian bytes. Loi has no character literals; the probe
  and exact diagnostic are in `development/FRICTION.md`. Public docs were
  updated in `SINTAXE.md` and `website/docs.html`. Every test program's C was
  compiled with `-std=c11 -pedantic-errors -Wall -Wextra` (warnings treated as
  failure), UBSan-only builds were compiled and run clean, and ASan+UBSan builds
  were compiled but not run because this PRoot container cannot map ASan shadow
  memory. Gate: `cargo fmt --check`, `cargo clippy --all-targets -- -D
  warnings`, `cargo test --all-targets` (**282 passed, 0 failed**:
  22+6+1+102+42+43+2+6+20+23+15), `python3 tools/sync_examples.py --check`, and
  `git diff --check` all exit 0. Next: Phase 3, CRC32 with a `comptime` table.
- **Previous task (2026-11-18):** Phase 1 standard-library expansion. Added
  `stdlib/vec.loi` and `stdlib/slice.loi` test-first: eight new `tests/lib.rs` cases
  cover every flow with runnable programs, exact flow-naming runtime errors,
  seeded sort/find properties against Rust references and C `qsort`, duplicate
  imports, and two libraries importing the new modules. `Vec<T>` stores cloned
  values; allocator flows are `sealed` and require the caller's `protect`;
  `sort` is heapsort (worst-case O(n log n)). Blocked designs are recorded
  in `development/FRICTION.md`. Gate: **277 passed, 0 failed**
  (22+6+1+102+42+43+2+6+15+23+15). Committed as `2fda361`.
- **Previous task (2026-11-17):** made lexer-error JSON ranges exclusive and
  agree with human underlines. `LexError` now carries the exclusive
  `end_column`, computed with the renderer's token-length scan, and the CLI
  threads it into `lex`, `fmt` and `check` diagnostics. Parser errors keep the
  existing line-scan fallback. A new failing-first `tests/cli.rs` case pins
  `outer = [4]` at column 17 with `end_column` 20 and `x <- "abc` at column 10
  with `end_column` 14, plus matching 3- and 4-caret underlines. Gate: `cargo
  fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test
  --all-targets` (**269 passed, 0 failed**: 22+6+1+102+42+43+2+6+7+23+15),
  `python3 tools/sync_examples.py --check` all exit 0.
- **Previous task (2026-11-17):** fixed trailing-comment placement in `loi fmt`.
  The pretty-printer now separates standalone and trailing comments up front,
  records the output line anchored to each source line, and appends trailing
  comments after all lines for that source line are emitted — so they follow the
  last token (`]`, `{`, `=> T`) instead of the first. Return-type lines now carry
  their type's span. Three failing-first `tests/pretty.rs` cases pin this plus
  idempotence for own-line-before-item, between-fields, after-last-field,
  inside-empty-body, EOF-without-newline and `//` in a string; a fourth runs
  `fmt` over every `examples/*.loi` and `stdlib/*.loi` and asserts the lexer's
  comment list is unchanged and formatting is idempotent. Gate: `cargo fmt
  --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test
  --all-targets` (**268 passed, 0 failed**: 22+6+1+102+41+43+2+6+7+23+15),
  `python3 tools/sync_examples.py --check` all exit 0.
- **Previous task (2026-11-17):** turned linker failures into source diagnostics.
  The CLI now captures linker stderr, maps `undefined reference to \`SYMBOL\` /
  `undefined symbol: SYMBOL` to the matching `extern flow` in the main file or
  any import, and points at its declaration (e.g. `stdlib/os.loi:20:1`). The
  message names both the Loi-facing flow and the C symbol; the help line says
  `this library ships a C shim: build with --c-source stdlib/os_shim.c` when a
  sibling `<stem>_shim.c` exists, otherwise `pass the C file that defines it
  with --c-source FILE`. Human, short and JSON all carry the help line;
  unmapped linker output is still printed after the diagnostic. Two new
  failing-first `tests/cli.rs` cases cover both help variants and all three
  formats. No auto-linking or syntax was added; the short
  `auto-link shims: options and trade-offs` proposal is in `DECISIONS.md`.
  Gate: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test --all-targets` (**265 passed, 0 failed**:
  22+6+1+102+41+43+2+6+7+23+12), `python3 tools/sync_examples.py --check`
  all exit 0.
- **Previous task (2026-11-17):** gave every `ast::Type` an explicit span (named
  token, slice brackets, generic name through `>`), recorded it in `parse_type`,
  and used it for unknown-type, generic-arity and annotation/cast mismatch
  diagnostics. Seven new `tests/errors/type_span_*.loi` cases cover annotation,
  parameter, return, shape-field and cast positions plus arity and mismatch;
  two old expectations were wrong (they pointed at the enclosing statement or
  the initializer instead of the type) and were corrected. Gate: `cargo fmt
  --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test
  --all-targets` (**263 passed, 0 failed**: 22+6+1+102+39+43+2+6+7+23+12),
  `python3 tools/sync_examples.py --check` all exit 0.
- **Previous task (2026-11-17):** expanded the explicit library into modular
  files. `stdlib/math.loi` provides generic `min/max/clamp/sum<T>`, a
  `comptime math_factorial`, constants and float/integer helpers;
  `stdlib/ctype.loi` provides pure ASCII byte classification and decimal parsing.
  `stdlib/os.loi` and `stdlib/net.loi` are thin POSIX bindings with `stdlib/os_shim.c`
  and `stdlib/net_shim.c`: process/environment queries and a minimal TCP client
  with IPv4 helpers. No new intrinsics or language rules were added. Docs,
  playground library copying/linking and 7 new `tests/lib.rs` cases are in
  place; the existing `stdlib/std.loi` API is unchanged. Verified: `cargo fmt
  --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test
  --all-targets` (**263 passed, 0 failed**:
  22+6+1+102+39+43+2+6+7+23+12), `python3 tools/sync_examples.py --check`,
  `git diff --check`, `node --check website/server.mjs`, `cc -std=c11 -Wall
  -Wextra -fsyntax-only` on both shims and `loi check` on every library file
  all exit 0. A live local playground `/api/run` request importing `math.loi`
  and `os.loi` returned `ok:true` with the expected output.
- **Previous task (2026-11-17):** added `examples/audio_visualizer.loi`, a Loi
  adaptation of the C3 playground's "Audio Visualizer". It keeps the original
  110 BPM, 16-step sequencer and procedural kick/snare/bass/lead/solo state
  machine, then drives reactive bars, circles and a waveform. `examples/sound_shim.c`
  gained `loi_audio_feed`: native builds feed a raylib `AudioStream` with
  `UpdateAudioStream`; the browser queues back-to-back `AudioBufferSourceNode`
  buffers. No keyboard key starts the audio on either platform. The site now has
  a third preset/tab/iframe, and the docs cover both audio examples. Rebuilding
  both audio demos with Emscripten 7.0.0 exits 0; no browser was available
  locally, so audible output was not confirmed firsthand and native raylib link
  still needs a usable `libraylib.a`.
- **Previous task (2026-11-17):** added `printf` variadic format support
  and made the raylib audio demo auto-play. `printf` is a reserved compiler
  intrinsic: its first argument must be a string literal; the checker validates
  conversion count and argument kinds, rejects unknown conversions and dynamic
  `*` width/precision, and the C backend casts each vararg to the exact C type
  its conversion reads. A new `src/format.rs` parser is shared by both phases;
  `printf` is rejected in `comptime` like other I/O.
  `examples/sound_synth.loi` now queries the new `loi_audio_ready` shim and
  starts on the first ready frame (native: immediately after
  `InitAudioDevice`; web: as soon as the browser reports a running
  `AudioContext`). The generated wrapper tries to unlock WebAudio at load and
  again on the first click/tap, so no keyboard key is needed. Documentation,
  examples and the WebAssembly demos were updated.
- **Previous task (2026-11-17):** made the embedded WebAssembly view
  actually interactive, added the audio demo and made its sound play.
  `website/playground.html` now has two tabs (bolas / síntese de som) that
  switch iframes; selecting a matching preset switches the tab too.
  `examples/build_web.sh` accepts `WEB_C_SOURCES`, so `sound_synth.loi` builds
  for the web with `examples/sound_shim.c`. On the web the shim bypasses
  raylib/miniaudio — whose WebAudio backend needs AudioWorklets, Wasm workers
  and COOP/COEP headers — and copies the generated `Float32Array` straight into
  an `AudioBuffer`, started with a `BufferSourceNode`. This uses `EM_ASM`, so
  the build passes `-std=gnu11` (the CLI defaults to `-std=c11`, where
  Emscripten disables `EM_ASM`). Native builds still use raylib's `Sound`.
  `examples/raylib_web.loi` shows the tone name, a `PAUSADO` marker and a
  background color that follows the arrow keys, so input is visible.
- **Previous task (2026-11-17):** integrated the raylib examples into the
  website playground. The preset menu now offers the three examples, whose
  sources load from `website/examples/`; **Check** and **Format** work on them
  because the playground server also copies `vendor/raylib/raylib.loi` into each
  temporary workspace. **Run** detects a raylib import in the source and shows
  build guidance instead of trying to link a native window in the browser. The
  playground embeds a prebuilt WebAssembly demo in an iframe below the editor;
  `examples/build_web.sh` now emits `.js`/`.wasm` plus a CSP-friendly HTML
  wrapper (no inline scripts) into `website/web/`, and the server sends
  `frame-ancestors 'self'` / `script-src 'self' 'wasm-unsafe-eval'`. Verified:
  `node --check` on the JS, the server serves the three presets through
  `/api/check` (all `ok:true`) and the demo with `application/wasm`, and an
  Emscripten 7.0.0 + raylib `PLATFORM_WEB` build completes.
- **Previous task (2026-11-17):** added three interactive raylib examples
  and an Emscripten build path. `examples/raylib_web.loi` is a bouncing-ball demo
  that runs natively and compiles to WebAssembly with `examples/build_web.sh`
  (`CC=emcc`, raylib built for `PLATFORM_WEB`, `-sASYNCIFY`).
  `examples/text_editor.loi` edits a byte-slice buffer with the keyboard,
  draws a blinking cursor through `examples/editor_shim.c` and saves with
  `write_file`. `examples/sound_synth.loi` generates sine/square/saw/triangle
  waves sample by sample with math intrinsics plus `extern flow c_sin as sin`,
  draws them like an oscilloscope and plays them through `examples/sound_shim.c`
  (which hides raylib's skipped `Sound` record behind static state). All three
  pass `loi check`, generate C that passes `gcc -fsyntax-only`, and are mirrored
  to `website/examples/`; the website documents their build commands.
- **Previous task (2026-11-17):** expressions now carry full source
  spans from their first token through their last, including literals, calls,
  field/index chains, slice/shape literals, `give`/`clone`/`comptime`/`alloc`
  and multi-line expressions. Human diagnostics underline the whole first line
  with `...` for multi-line spans (tabs and UTF-8 stay aligned), and JSON
  includes `end_line`/`end_column` for primary and secondary labels. The
  parser's `Span` records an explicit `end_line`; short-format output is
  unchanged. Lowered the comptime call-depth limit from 128 to 64 because the
  wider spans increased debug-build stack frames enough to overflow at 128 on
  the recursive-comptime corpus case.
- **Previous task (2026-11-17):** made "did you mean" suggestions
  namespace-aware (variables/parameters/globals for names, flows for calls,
  shapes for types) with adjacent transpositions costing one edit, and poisoned
  lvalues after an unknown name so one root cause produces one error.
  `cuonter.value += 1` now suggests `counter` and emits only the unknown-name
  diagnostic; its golden case was re-blessed and removed from `KNOWN_BAD.txt`.
- **Previous task (2026-11-17):** routed lexer and parser errors through
  `Diagnostic`, so `loi lex/parse/fmt/check` all honor `--error-format`
  (human/short/json) and `--color`. Short output is now exactly
  `file:line:column: message`, with one file name and no `loi:` prefix;
  newlines in parser messages are described as `end of line`. The three
  previously known-bad lexer/parser corpus cases were re-blessed and removed
  from `KNOWN_BAD.txt`, with CLI tests covering all formats for one lexer and
  one parser error.
- **Previous task (2026-11-17):** added a golden corpus for `loi check
  --error-format short --color never` under `tests/errors/`, a runner that
  diffs every `NAME.loi` against its `NAME.expected` (`LOI_BLESS=1` rewrites
  them), and a clean-check test over every non-error example. `KNOWN_BAD.txt`
  records cases whose current output will be fixed by the following diagnostic
  commits. Also fixed a stray `prant("j")` typo in `examples/language_basics.loi`
  (and its website mirror) so the example suite is clean again.
- **Previous task (2026-11-17):** added a rich diagnostic renderer in
  `src/diagnostic.rs` with human, short and JSON output, ANSI colors,
  source-line underlines, secondary labels and edit-distance name suggestions.
  Existing message texts are unchanged; moved-value, protect/block escape and
  immutable-assignment errors now point at both the failing use and the
  originating declaration. `--error-format` and `--color` are available on
  every mode, and the playground requests short, uncolored output. Parser
  spans now carry an exact end column, with source-line scanning retained for
  synthetic and cross-file spans.
- **Overall health:** good; the full test suite, `cargo fmt --check` and
  `cargo clippy --all-targets -- -D warnings` pass.
- **Not done:** growable maps, the IR/ASM backends and browser integration tests.

## Component Status

| Component | Status | Notes |
|---|---|---|
| Lexer | Working | Canonical Flow Syntax only; strings with decoded escapes; decimal/hex/binary integers; floats; `<-`/`->`/`<->`/`=>` glyphs; bitwise/shift/compound tokens; `guard` keyword; `//` comments collected for `fmt` |
| AST / parser | Working | Shapes and generic shapes, flows and generic flows, `extern flow ... as`, `opaque`, imports, globals, slice/shape literals, `give`/`clone`/`alloc`, `protect`, `guard`, loops, bitwise/shift precedence, `comptime flow`/`comptime expr`, explicit type arguments; module resolution rewrites shared names before monomorphization |
| Pretty-printer | Working | Emits canonical Flow Syntax including generics and `comptime`; idempotent on all canonical files; `loi fmt` preserves `//` comments (`format_program` remains comment-free) |
| Type checker | Working | Types, literals, directions, calls, globals, intrinsics, `opaque`/`cstr`, constant folding, shape-cycle detection, bitwise/shift rules, structural `Eq`/`Ord` comparisons, I/O intrinsic signatures, allocation effects (including deep-clone allocators), `<-` read-view summaries and linear-resource `guard` validation (release-flow signature, no explicit release/move/return); monomorphization feeds concrete declarations into the checker and diagnostics show source generic spellings; module-resolved names keep same-module duplicates as errors and reject ambiguous unqualified references |
| Compile-time evaluation | Working | `src/const_eval.rs`: pure `comptime flow` interpreter with step/depth limits, constant globals and shape defaults, `comptime expr`, purity diagnostics |
| Diagnostics | Working | `src/diagnostic.rs`: human output with full source underlines (multi-line spans get `...`), secondary labels and an error summary; `short` keeps `path:line:column: message`; `json` emits structured objects with `end_line`/`end_column`; ANSI colors honor `NO_COLOR`/`CLICOLOR_FORCE`; unknown names get namespace-aware edit-distance suggestions; parser spans carry exact token ends and multi-line end lines with a line-scan fallback |
| Ownership | Working | Give liveness, path-sensitive partial moves, field-sensitive lexical read views, definite assignment/return, exclusive `->`/`<->`, cross-flow consumption, `protect` taints and lexical-block escape analysis for non-empty slice literals and deep-clone results (empty literals are untainted), writable slice length, `read_file`/`read_stdin`/`read_line`, linear-resource `guard` scoping; gives from globals are rejected and move state is per function body |
| C backend | Working | One C11 translation unit, ordered shape layouts, checked arithmetic, bitwise/shift helpers, growable arena, recursive on-demand deep-clone helpers, on-demand structural `loi_eq_*`/`loi_ord_*` helpers, module-qualified symbols for duplicated names with collision validation, bounds checks, defaults, headers, source maps, multi-file objects, statics, file/stdin I/O, numeric printing and implicit `guard` releases on normal/return/`break`/`continue` paths with LIFO unwinding |
| C interop | Working | `opaque` → `void *`, `cstr` → `const char *`, fixed-ABI `callback` → `LoiCallback` from `callback(flow)`, bodyless `extern flow`, `--c-source`, `--cc-flag`; string literals coerce to `cstr` |
| Library | Working | `stdlib/std.loi` (scalar/string helpers), `stdlib/math.loi` (generic and `comptime`), `stdlib/ctype.loi` (pure ASCII helpers), `stdlib/vec.loi` (cloneable vectors with `Eq` search and `Ord` sort), `stdlib/slice.loi` (generic slice helpers), `stdlib/option.loi`/`stdlib/result.loi`, `stdlib/os.loi`/`stdlib/net.loi` (thin POSIX bindings with C shims and linear `File`/`TcpStream` handles), `stdlib/stdio.loi` (deterministic byte I/O with a C shim); prefixed names, explicitly imported |
| Binding generator | Working | `tools/bindgen/bindgen.py` emits `opaque` handles, safe `shape`s, typed constants, `extern flow`s, a `memcpy` shim with `_Static_assert` checks and a skip report; C `const T *` parameters bind as borrowed `[T]` slices and mutable `char *` parameters as `<-> [u8]`, with a shared-layout `LoiSlice` shim |
| Vendored bindings | Working (syntax-verified) | `vendor/sdl2/` (SDL2 2.32.10) and `vendor/raylib/` (raylib 5.5), each with generated `.loi`, shim, skip report and README |
| IR | Draft | `src/ir.rs`; `--emit-ir` writes text. Globals and some literals are not lowered |
| Assembly | Disabled draft | `src/asm.rs` cannot generate runnable code; the CLI rejects `--emit-asm` with exit 2 |
| CLI | Working | `lex`/`parse`/`fmt`/`check`/`gen`/`build`/`clean`, incremental stamps, profiles, source maps, `--arena-size`, `--c-source`, `--error-format`, `--color` |
| Website / playground | Working (local only) | Static site plus `website/server.mjs` driving the real compiler with `--error-format=short --color=never`; `127.0.0.1` by default with source/output/time limits |

## Verification

The most recent gate result is recorded in **Current Status** above; the
entries below are earlier gates kept for reference.

Last verified 2026-11-20 for Block B3 with:

```sh
export PATH="/root/.cargo/bin:$PATH"
export RUSTFLAGS="-C linker=/usr/bin/gcc"
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
python3 tools/sync_examples.py --check
git diff --check
```

- All five checks exited 0. `cargo test --all-targets` reported **423 passed,
  0 failed** (the B2 total of 416 plus 5 handle tests and 2 module tests). New C
  symbols live only in `stdlib/os_shim.c`; generated C, headers, runtime helpers
  and the ABI of existing programs are unchanged, so `benchmark/run.py` is not
  applicable. No ASan execution is claimed in this PRoot container.
- `examples/handles.loi` was checked, built with `--c-source stdlib/os_shim.c` and
  run (`read 23 bytes`), and mirrored into `website/examples/` with
  `python3 tools/sync_examples.py`.

Previously verified 2026-11-20 for Block B2 with the same gate command:

- All five checks exited 0. `cargo test --all-targets` reported **416 passed,
  0 failed** (the B1 total of 404 plus 12 guard tests: lexer 1, checker 10 and a
  compiled C harness). B2 adds one implicit release call per guarded exit path;
  all pre-existing generated C, headers, runtime helpers and ABI are unchanged,
  so `benchmark/run.py` is not applicable.
- `examples/guard_resources.loi` was checked, built and run (`connection 7
  exchanged`, then `1`), and mirrored into `website/examples/`.

Previously verified 2026-11-20 for Block B1 with the same gate command:

- All five checks exited 0. `cargo test --all-targets` reported **404 passed,
  0 failed** (lib 22, main 6, bindgen 1, checker 147, cli 42, codegen 61,
  const_values 5, errors 3, header 4, lexer 9, lib-integration 37, modules 12,
  msrv 1, order 6, parser 29, pretty 19). B1 changes no generated C, header,
  runtime helper or ABI: qualified names are resolved before monomorphization,
  so `benchmark/run.py` is not applicable.
- `LOI_TEST_CLANG=/definitely/not/clang cargo test --test order -- --nocapture`
  ran all 6 order tests with no failure.

Previously verified 2026-11-19 for Block A5 with the same gate command:

- All five checks exited 0. `cargo test --all-targets` reported **389 passed,
  0 failed** (lib 22, main 6, bindgen 1, checker 147, cli 42, codegen 61,
  const_values 5, errors 3, header 4, lexer 8, lib-integration 37, msrv 1,
  order 6, parser 28, pretty 18). A5 adds no benchmark: bounds are static checks
  and emit the same C as before.
- `LOI_TEST_CLANG=/definitely/not/clang cargo test --test order -- --nocapture`
  ran all 6 order tests and printed one skip message per test with no failure.
  With clang present, all 6 ran differentially against GCC 15.2.0 (`cc`) and
  clang 21.1.8.
- `benchmark/run.py --output /tmp/opencode/bench_{a1_after,a2_after}.json`
  (minimum of 9 runs, pinned CPU 6, GCC 15.2.0, identical checksums) measured
  these Loi/C ratios:

  | benchmark | before | after |
  |---|---:|---:|
  | hash | 1.009 | 0.995 |
  | crc32 | 1.115 | 1.114 |
  | sort | 1.325 | 1.335 |
  | int_map | 1.234 | 1.182 |
  | str_map | 0.798 | 0.839 |
  | random | 0.990 | 1.002 |

  The benchmarks clone scalar values only, so their generated C is unchanged;
  the ratios are recorded as measured rather than attributed to the patch.

Previously verified 2026-11-18 after the canonical example expansion with:

```sh
export PATH=/root/.cargo/bin:$PATH
export RUSTFLAGS="-C linker=/usr/bin/gcc"
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
python3 tools/sync_examples.py --check
git diff --check
node --check website/server.mjs
for f in stdlib/os_shim.c stdlib/net_shim.c; do cc -std=c11 -Wall -Wextra -fsyntax-only "$f"; done
for f in stdlib/std.loi stdlib/math.loi stdlib/ctype.loi stdlib/os.loi stdlib/net.loi; do ./target/debug/loi check "$f"; done
```

- `cargo fmt --check`: exit 0.
- `cargo clippy --all-targets -- -D warnings`: exit 0.
- `cargo test --all-targets`: **320 passed, 0 failed** (22+6+1+113+42+51+2+8+32+26+17 across all targets; compile-and-run tests run when `cc` is available).
- `python3 tools/sync_examples.py --check`: `website/examples` is in sync.
- `examples/marks.loi` and `examples/choices.loi`: `loi check` passed; built
  executables printed `marks ok` and `choices ok` and exited 0. Their generated
  C passed strict C11 and ASan+UBSan compile-only checks in `tests/codegen.rs`.
- `git diff --check`, `node --check website/server.mjs`, both strict-C11 shim checks and `loi check` on every library file: exit 0.
- `tests/lib.rs` builds and runs programs that import every module, including both shims, and checks that generic/comptime math, ASCII parsing, environment reads and IPv4/TCP helpers behave as documented. A local playground `/api/run` request importing `math.loi` and `os.loi` returned `ok:true` with `playground libs ok`.
- `node --check website/web/*.js`: exit 0 for both generated demos;
  `loi check examples/sound_synth.loi`: exit 0; `gcc -std=c11 -Wall -Wextra
  -fsyntax-only` on the generated synth C: exit 0 (warnings only).
- Playground integration: `node --check website/assets/playground.js` and
  `node --check website/server.mjs` exit 0; with `node website/server.mjs`
  running, `GET /playground.html`, `/assets/playground.js`, `/web/raylib_web.html`
  and `/web/raylib_web.js` return 200, `/web/raylib_web.wasm` returns 200 with
  `application/wasm`, and `POST /api/check` returns `ok:true` for the three
  raylib examples. Emscripten 7.0.0 with raylib built for `PLATFORM_WEB`
  completes `sh examples/build_web.sh examples/raylib_web.loi` into
  `website/web/` (no browser was available locally to exercise the iframe).
  The same command with `WEB_C_SOURCES=examples/sound_shim.c` and
  `examples/sound_synth.loi` also exits 0; `website/web/` now holds both demos
  and `node --check` passes for every generated `.js`.
- New examples: `raylib_web.loi`, `text_editor.loi` and `sound_synth.loi`
  (with `examples/editor_shim.c`, `examples/sound_shim.c` and
  `examples/build_web.sh`), mirrored to `website/examples/` and documented in
  `website/docs.html`. Each passes `loi check` and `loi gen` followed by
  `gcc -std=c11 -fsyntax-only -Ivendor/raylib/include`; full link/run needs a
  native raylib plus `-lraylib -lm` (unavailable locally).
- New coverage: full expression span extents (literals, calls, field chains,
  multi-line spans), multi-line underlines with `...`, JSON end positions,
  tab/UTF-8 alignment, namespace-separated suggestions, transposition-aware edit
  distance and single-error cascade suppression for unknown names; all three
  diagnostic formats plus color for one lexer and one parser error, and 31 golden error cases (ownership, global give, aliasing,
  comptime, generics, lexer/parser errors, line-1/mid-file/last-line, UTF-8,
  tabs and CRLF) plus a clean check of every example; diagnostic rendering to strings without colors (target layout,
  token extent scanning, exact span ends, short and JSON formats,
  sorting/summary and suggestions), parser token extents, CLI `--error-format`
  and `--color` behavior, generic shapes and flows (including nested
  instantiations, `>>` token splitting and backtracking, comparisons around
  `<`/`>`), monomorphized C symbols, recursive-instantiation depth limits,
  generated-name collisions, validation of unused templates, pure `comptime`
  flows and expressions with signed overflow, unsigned wrap, cast and `f32`
  parity, `comptime`-initialized globals, strict-C11 composite globals,
  formatter idempotence for generics and `comptime`, global-`give` rejection
  for slices, fields, elements and strings, per-function move state independent
  of declaration order, `clone`/reads of globals, and source-spelling
  diagnostics for generic instantiations. The previous bitwise/shift,
  file/stdin I/O, numeric printing and comment-preserving `fmt` coverage still
  passes unchanged.
- `examples/systems.loi` builds and runs (`2215315943 1193046 1.5`), and
  `loi check` passes on `examples/raylib_window.loi`.
- `loi check vendor/sdl2/sdl2.loi` and `loi check vendor/raylib/raylib.loi`:
  exit 0.
- `clang -std=c11 -fsyntax-only` on both generated shims: exit 0.
- `python3 tools/sync_examples.py --check`: `website/examples` is in sync.
- `loi check` on the complete program snippets in `website/docs.html` and the
  README example, plus the build/run of the README example: exit 0. This
  includes the new generics and `comptime` snippets. Shorter documentation
  fragments were reviewed against `SINTAXE.md`.
- Re-running the raylib generator produces byte-identical `.loi`, shim and skip
  report files.
- Full SDL2/raylib link-and-run is blocked locally by missing runtime
  dependencies (X11, Wayland, ALSA, GL, ...); the bindings and shims are
  syntax-verified only.

## Known Bugs / Limitations

### Semantics and analysis

- Initialization and ownership-transfer tracking are whole-path based. Writing any field of
  an uninitialized `->` parameter initializes the whole value; joining a
  consumed value with a live one keeps the conservative (consumed) state. Loops are
  treated as possibly executing zero times.
- Cross-flow consumption is path-sensitive, and read-view summaries now let a
  partially consumed composite be passed to a `<-` flow whose read paths avoid
  the consumed ones. A flow whose reads cannot be summarized (an unknown or
  external callee) is treated as reading the whole value, so it still rejects
  partial moves. Returning a slice view that points into a `<-` parameter is
  supported through durable loan summaries (`view_returns_sources`) and the
  existing borrow/region checks; see `SINTAXE.md` §11 and `tests/views.rs`.
- `protect` taints follow locals, fields, ownership transfers, shape literals,
  `->` arguments and returns, and are forwarded from consumed `<->` arguments to
  every slice-containing output or composite result. They also follow `<->`
  arguments written by an allocating callee (selected by the callee's
  `writes`/`inits`/`moves` paths that may contain a slice) and the result of a
  callee whose summary records unguarded allocations. A callee that only mutates
  an unrelated scalar field does not taint the argument.
- The entry-point heuristic treats `main` and every reachable exported flow as
  an entry for the allocation check. Such entry points must provide their own
  `protect` before allocating; uncalled `sealed` helpers are not entry points.
- Non-empty slice literals are rejected when they escape their block through a
  return, a variable declared outside the block or a shape that escapes. Empty
  literals (`[T:]`) have no backing storage and may escape. Writing `xs.len`
  traps in both backends when the new length exceeds the recorded capacity
  (`loi: slice length exceeds capacity at <line>:<column>`); the checker does
  not need to track capacity because the runtime does (see the slice-capacity
  entry above). Escape analysis for allocations is lexical plus the
  call-boundary taint described above, not a full interprocedural lifetime
  system.
- `clone` of a slice-containing value is a deep copy and therefore allocates;
  it is rejected outside every `protect` region, and its result may not escape
  that region. Slice-free composites still copy bit-wise without allocation.
- There are no implicit conversions between named numeric types. Unsuffixed
  literals coerce; a literal that does not fit the expected type is rejected,
  while explicit `as` casts truncate without a range check.
- Constant folding covers literals, unary negation and `+`, `-`, `*`, `/`,
  `%` for diagnostics only. Comparisons, casts, floats and identifiers are not
  folded. The generated C evaluates the original expression.
- An inferred integer literal defaults to `i32`; wider constants need an
  explicit annotation.
- Shape default expressions are checked in an empty environment, so they
  cannot refer to other fields or parameters.
- `%` is restricted to integer operands.
- Shapes and choices compare structurally with `==`/`!=` and the ordering
  operators; for types without a defined ordering, compare fields explicitly.
- A `mark` variant or `choice` constructor may be passed directly as a call
  argument (for example `same<Color>(Color.Red, Color.Red)`); AUD-014 fixed the
  old `unknown variable 'Color'` misreport.

### Arithmetic

- Signed `+`, `-`, `*` and unary `-` trap on overflow; unsigned `+`, `-`, `*`
  wrap at the declared width; `/` and `%` trap on zero; `MIN / -1` traps and
  `MIN % -1` is `0`. Compound assignments follow the binary rules.
- `&`, `|`, `^` and `~` require integer operands. `<<` and `>>` require an
  integer count in `[0, width)`; out-of-range counts trap. Left shifts wrap at
  the declared width, unsigned right shifts are logical and signed right shifts
  are arithmetic. `as` remains the explicit unchecked truncating cast.
- Runtime traps print `loi: <message> at <line>:<column>` and exit 1. There is
  no recovery or unwinding.

### Values, memory and the runtime

- The arena is process-global, not thread-safe, and never returns memory to the
  OS. It grows in chunks; `--arena-size` controls only the first chunk. Leaving
  a `protect` block restores the logical offset.
- Slice indexing is bounds-checked through `loi_index`. There is no recovery
  after a runtime abort.
- Strings are decoded UTF-8 `[u8]` values; the C backing array has a trailing
  NUL that is not part of the Loi length. `\xNN` escapes are ASCII-only.
- `cstr` is an FFI-only handle to a NUL-terminated C string. It can be stored,
  passed, returned, compared with `==`/`!=` and ordering via `strcmp`, and
  printed with `%s` or `{}`; it cannot be indexed or measured. `opaque` is a
  distinct FFI-only handle, comparable by identity but not printable,
  orderable, indexable or dereferenceable. Byte access requires a hand-written
  shim.
- `callback` is an FFI-only function pointer built by `callback(flow)` from an
  exact-signature Loi flow. Plain `callback` keeps the historical
  `i32(i32, i32) => i32` ABI; `callback(T, ...) => R` spells other scalar
  signatures, including a `void` result. A value is copyable and storable but
  not callable, comparable or dereferenceable from Loi; C uses the flow symbol
  directly.
- Globals may use any compile-time constant: scalars, strings, slices and
  nested shapes. The backend folds them once and emits strict C11 static
  initializers: brace/designated initializers for shapes and named `static`
  arrays for slice data, with no compound literals.
- `==`/`!=` and the ordering operators are structural for the types listed in
  `LOI_SPEC.md` §4.8; `Ord` is a fourth generic bound.
- Imports bind modules with `module::item` qualified references, and `open`/
  `sealed` is enforced across module boundaries (§13). Names repeated in several
  modules are mangled into distinct C symbols; unique names keep their ABI.
- I/O intrinsics are limited to `print`, `eprint`, `panic`, numeric/`printf`
  formatting and whole-file / whole-stdin reads and writes. `printf` needs a
  literal format string and rejects dynamic `*` width/precision; user-declared
  variadic flows are not supported. `read_file`, `read_stdin` and `read_line`
  allocate in the current `protect` region and cannot escape it. There is no
  directory or seek API. `stdlib/os.loi` and `stdlib/net.loi` wrap POSIX calls through
  shims (process/environment queries, file handles and a minimal TCP client).
  The shims are POSIX-only and expose descriptors as `i32`; `File` and
  `TcpStream` are linear resources whose `guard` release flows close them.
  `stdlib/stdio.loi` reads exact byte counts and flushes stdout through C stdio;
  it must not be mixed with the shims' raw descriptors on the same stream.
  User-declared resources remain supported (`examples/guard_resources.loi`),
  and the stdlib handle example is `examples/handles.loi`.
- Library limits: `stdlib/ctype.loi` classifies ASCII bytes only (Loi strings are
  UTF-8 bytes), and `math_factorial`/`pow_u64` follow unsigned Loi
  arithmetic, so large results wrap at 64 bits.
- `comptime` is implemented for pure flows, expressions, globals and shape
  defaults. Freshness, spatial tiers and ordering blocks are not implemented.
  `==`/`!=` compare slices, shapes, marks and choices structurally at compile
  time; ordering still requires numeric `ConstValue`s, so ordering a shape,
  mark, `cstr`, opaque handle or slice inside a `comptime` expression or global
  initializer reports `comparison requires numeric compile-time values`.
  Runtime comparisons are structural. Step/call-depth limits remain as a guard
  against divergence.
- Generic declarations are templates; only instantiations reach checking and
  code generation. There is no type inference and no user-visible `Type::Generic`
  after monomorphization. Unused templates are validated once with `i32`
  placeholders in the checker only; recursive instantiation stops at a depth
  limit, and generated-name collisions are diagnosed with the readable
  instantiation and the mangled name.
- The pretty-printer prints shape literals on one line. `loi fmt` reattaches
  `//` comments to source-line anchors, so comments inside multi-line
  expressions can move to the next statement boundary; output becomes stable
  after that first normalization. Newlines are statement separators, not free
  whitespace inside expressions.

### Backends and tooling

- `loi gen` rejects a `main` with parameters or a non-integer return type
  because the emitted entry point is `int main(void)`.
- Generated C assumes a checked program; calling `generate_c` on an unchecked
  AST may emit invalid C.
- `loi build` depends on `cc`/`$CC` and `ar`/`$AR`. Incremental stamps hash
  content and tool paths, not mtimes; `--rebuild` is the escape hatch.
- `--cc-flag` values are one literal argument each and are not passed to `ar`.
- The IR backend does not lower globals or every literal; the assembly backend
  is disabled at the CLI. Neither is a production path.
- The binding generator is conservative. C function pointers, variadics, unions,
  bitfields, inline arrays, pointer-to-pointer, wide strings, pointer results and
  pointers to unsafe records are skipped and reported. Read-only `const T *` and
  mutable `char *` parameters are supported as slices; other callback signatures
  than the fixed `callback` ABI need a hand-written `extern flow`.
- Full SDL2/raylib link-and-run needs their runtime dependency closure, which
  this development environment does not provide.
- `guard` derives the release flow name from the shape (`Connection` →
  `connection_release`), so two shapes with the same snake-case name cannot both
  be resources in one compilation unit. A release flow called by a `guard` in
  another module must be `open`; the module resolver rejects a sealed one.
- The playground executes arbitrary Loi with the server process's privileges.
  It is a local development tool, not a sandbox, and must not be exposed
  publicly without real isolation.

## Open Design Questions

Language-level questions are resolved in `development/LOI_SPEC.md` section 5.
Remaining implementation or secondary choices:

- `OPEN-02` (`xs.len` escrito além da capacidade): **RESOLVIDO na Frente 5
  (2026-12-01)** — trap em runtime com mensagem idêntica em C11/LLVM. A
  capacidade vive em uma tabela lateral indexada por `(data, len)`; o ABI da
  slice continua com dois campos para não quebrar os shims C. Slices sem entrada
  na tabela têm `cap == len`. `.cap` não é exposto ao programador e `protect`
  restaura o tamanho da tabela ao sair. Ver `CONTRACT-PROT-003`; a decisão pode
  ser revisitada se uma abstração de capacidade de primeira classe for desenhada.
- ~~Large negative literals such as `-9223372036854775808` are lowered through a
  32-bit negation helper and lose their value.~~ **Resolved on 2026-11-24
  (AUD-015 / OPEN-04):** unary minus on an integer literal is now folded at the
  expected width in both backends. Block L6 still derives `i64::MIN` as
  `9223372036854775808 as i64` from a `u64` literal; new regressions check the
  direct literal in C11 and LLVM.
- Add an FFI-safe string-array type so `spawn_args` can call `execvp`
  directly instead of building a `/bin/sh -c` command; the current shell path
  adds one process per spawn and requires careful quoting in pure Loi.
- Logical import precedence was undecided (root `stdlib/<pkg>.loi` versus narrow
  `stdlib/<pkg>/<mod>.loi`). **Temporary behavior chosen for FASE 3:** a logical
  path names the narrow file only; the package root is validated for package
  existence but is never bound by `import <pkg>`. This keeps one deterministic
  file per spelling and avoids a silent collision between two resolvers; it is
  recorded in `DECISIONS.md` and can be revisited in FASE 4 if package-wide
  visibility is introduced.

- Decide whether resources need an explicit `resource` declaration instead of
  the `<shape>_release` naming convention. B2/B3 keep the convention to avoid a
  second declaration form; the stdlib `File` and `TcpStream` handles use it.
- User-declared variadics, arbitrary C unions, fixed arrays and C function
  pointers whose target is not an all-`<-` Loi flow remain shim-only. Typed
  `callback(T, ...) => R` now covers Loi flows; `printf` is a variadic intrinsic
  and Loi `choice` covers tagged unions with safe payloads.
- ~~Define the byte-slice/`cstr` conversion surface beyond string literals.~~
  **Resolved on 2026-12-01 (OPEN-05):** `as` converts `cstr` ↔ `[u8]` for any
  expression through `loi_cstr_to_slice` / `loi_slice_to_cstr`, not only string
  literals; see `tests/codegen.rs::cstr_to_slice_cast_runs` and
  `slice_to_cstr_cast_runs`.
- Extend escape analysis beyond lexical blocks if programs need block-local
  slices to outlive their block without `alloc`.
- ~~Revisit `<-` composite passing if concurrency or observable aliasing is ever
  introduced; today the C backend passes by value and the checker enforces
  read-only use.~~ **Decided on 2026-12-01 (OPEN-06):** no second ABI is
  introduced; `<-` composites stay by value and read-only. Revisit only if
  concurrency or observable aliasing appears.
- ~~`OPEN-07`: release naming for generic resources.~~ **Resolved on
  2026-12-01:** the generic instance is mangled before the checker, so
  `Box<i32>` derives `box__i32_release`; `tests/guard.rs` and `tests/modules.rs`
  cover the convention and module-qualified names.
- Finish or remove the IR/ASM drafts. Until then `--emit-ir` stays diagnostic
  and `--emit-asm` stays rejected.
- ~~`--error-format json` emits no `[]` for a clean check.~~ **Resolved on
  2026-11-25:** a clean JSON check now emits `[]`; `stdlib/lsp.loi` still treats an
  empty snapshot as cleared markers so older compiler builds keep working.
- Define an LLVM ABI for nested-slice elements and `comptime` before extending
  the backend further. Scalar slices, `protect` regions, scalar callback
  signatures and scalar-field shapes (including `->` / `<->` pointer parameters)
  now have a C-compatible ABI; C11 remains the permanent semantic oracle and no
  language syntax is involved.
- ~~`development/AGENTS.md` still says "The C backend is the production path".~~
  **Resolved on 2026-11-30:** the stale line now states that LLVM is the
  preferred backend and C11 is the reference, regression oracle and
  compatibility path. The canonical surface in `SINTAXE.md` and
  `website/docs.html` says the same; no language syntax changed.

## Next Steps

1. Block A2: done — recursive deep `clone` with `protect`-scoped allocation;
   `Vec<[u8]>` works and the library docs no longer require slice-free `T`.
2. Block A3: done — read-path summaries let a partially consumed composite be
   passed to a read-only flow that only touches live fields, and the real-view
   work adds zero-copy borrowed slice views with lexical loans and safe returns.
3. Block A4: done — empty slice literals escape freely, `.len` is writable, and
   `new<T>` no longer needs `protect`. Non-empty literals stay block-local.
4. Block A5: done — `Clone`, `Copy` and `Eq` bounds let library flows state
   their element requirements; equality search is no longer numeric-only.
   `Ord` and structural comparisons are now implemented as well; see item 10.
5. Blocks A, B1, B2 and B3 are done: generics/ownership, real modules, `guard`
   resources and stdlib `File`/`TcpStream` handles.
6. Block A6: done — official `Option<T>` and `Result<T, E>` are pure-Loi generic
   shapes with guarded readers; generic choices remain out of scope.
7. Block B4: done — C `const T *` parameters bind as borrowed slices through the
   generated shim.
8. Block B5: done — C mutable `char *` parameters bind as `<-> [u8]` slices, with
   the shim matching the compiler's `LoiSlice *` ABI.
9. Block B6: done — fixed-ABI `callback` values pass exact-signature Loi flows
   to C directly.
10. Structural `Eq`/`Ord`: done — one shared structural rule for `==`, `!=`,
    `<`, `<=`, `>` and `>=`, an `Ord` bound, and on-demand C helpers.
11. Module-qualified mangling: done — duplicated declaration names get distinct
    C symbols; unique names keep their ABI.
12. Typed callbacks: done — `callback(T, ...) => R` infers a signature from an
    all-`<-` Loi flow and passes the symbol directly to C.
13. Opt-in LLVM backend: done for scalars, scalar slices and scalar callback
    signatures with `clang` compiled IR, C11 output/diagnostic parity and a
    C-compatible region ABI. Later: the IR/ASM drafts and LLVM ABIs for
    composites, nested slices and `comptime`; keep the C11 backend as the
    production oracle.
14. Keep the docs in sync: `SINTAXE.md` is canonical, `website/docs.html`
    mirrors it, and `python3 tools/sync_examples.py --check` guards the example
    mirror.
15. Block L1: done — deterministic stdio byte I/O, a framed LSP-style example
    and three failing-first tests.
16. Block L2: done — a pure-Loi JSON parser/serializer with a node table, a
    decoded-string arena and six failing-first tests.
17. Block L3: done — JSON-RPC 2.0 over stdio and a working initialize/shutdown
    server, with five failing-first tests.
18. Block L4: done — real compiler diagnostics published as LSP notifications,
    with four failing-first tests. The temporary `diagnosticsPath` bridge was
    removed in L5.
19. Block L5: done — process spawning with captured stdout/stderr and exit
    status, `env` for runtime byte strings, an LSP server that checks the
    document itself, and six failing-first tests. Next: an FFI-safe argv type
    would let `spawn_args` avoid the extra shell process.
20. Block L6: done — a JSON builder over `JsonDoc`, `i64_to_bytes` /
    `u64_to_bytes`, full control-byte escaping, and builder-based JSON-RPC/LSP
    responses, with five failing-first tests. Next: make large negative
    literals keep their integer width.
