# Plano — expansão do backend LLVM e remoção de dependência de shims C

Data: 2026-12-05. Fonte de verdade complementar: `ROADMAP.md`, `PROGRESS.md`,
`CONTRACTS.md`, `FRICTION.md`. Este documento é o plano de execução; não substitui
os registros históricos.

## Objetivo

1. Fechar as lacunas restantes do backend LLVM listadas no fim da Frente 3, de
   forma que `loi build --backend llvm` aceite todo o subconjunto da linguagem que
   o C11 aceita, com paridade observável (stdout/stderr/exit).
2. Tornar `loi build --backend llvm` independente de qualquer `_shim.c` para o
   conjunto de módulos já migrados (`env`, `file`, `stdio`, `net`, `time`,
   `base64`) e migrar `process`, `lsp`, `jsonrpc` e `build/cache`.
3. Manter o C11 como oracle semântico e caminho de compatibilidade; remover
   shims apenas após equivalência verificada.

## Estado atual (resumo)

- LLVM: aceita escalares, shapes, marks, choices, slices (elementos escalares),
  globais constantes, `foreach`, `guard`, callbacks escalares, `opaque`,
  `extern flow` com assinaturas LLVM, `format`/`fmt::`, `--c-source` explícito.
- Rejeitado explicitamente pelo LLVM: chamadas indiretas/funções-valor,
  genéricos não resolvidos (templates não instanciados), variádicos declarados
  pelo usuário, callbacks com slices ou assinaturas aninhadas, callbacks/opaque/
  recursivos como elemento de slice, shapes com callbacks, `Code` não constante
  em globais, intrinsics sem lowering.
- Shims restantes: `process_shim.c`, `lsp_shim.c`, `stdio_shim.c`,
  `os_shim.c`, `net` (TCP), `encoding/jsonrpc` (via stdio/process), `build/cache`
  (globais + genéricos + `Vec<[u8]>` + `guard`).

## Fase L — expansão do LLVM (uma lacuna por commit)

Ordem sugerida (menor risco primeiro):

1. **Intrinsics restantes** — listar em `src/llvm.rs::gen_intrinsic` os
   intrinsics do C11 ainda ausentes; implementar lowering direto em IR usando
   os mesmos símbolos C (`loi_*`). Gate: `tests/llvm.rs` por intrinsic.
2. **`Code` não constante em globais** — permitir global inicializado por
   `quote`/`unquote` constante já avaliado pelo const_eval; rejeitar apenas
   valores runtime. Gate: teste em `tests/const_values.rs` + paridade LLVM.
3. **Callbacks com slices/assinaturas aninhadas** — estender a ABI de callback
   para passar `%LoiSlice` e ponteiros; validar com `clang -c`. Gate: novo teste
   `callback_slice_matches_c11`.
4. **Chamadas indiretas / funções-valor** — representar `fn(...)` como ponteiro
   opaco + tabela de chamada; restringir a callbacks registrados. Gate: teste
   de paridade.
5. **Variádicos declarados pelo usuário** — fora de escopo da linguagem
   (decisão 2026-11-17); manter rejeição explícita e documentada.
6. **Shapes com callbacks e slices aninhados como elemento de slice** — última
   etapa; exige layout estável e clonagem recursiva.

Critério de aceitação por item: teste failing-first em `tests/llvm.rs`, paridade
C11 ↔ LLVM (stdout/stderr/exit), `cargo test --test llvm` verde (exceto falhas
de ambiente por falta de `clang`), atualização de `LOI_SPEC.md` §6.2 e
`FRICTION.md`.

## Fase S — migração de shims para Loi puro

Ordem de migração (já iniciada):

1. `stdio` ✅, `env` ✅, `file` ✅, `net` (endereçamento puro) ✅, `time` ✅,
   `base64` ✅.
2. `os`: mover `path_exists`, `mkdir`, `sleep` (já migrado para intrinsic),
   `unix_time` (já migrado). Remover funções migradas de `os_shim.c`.
3. `process`: implementar `spawn`/`wait` via intrinsics de I/O + `protect`;
   manter `process_shim.c` apenas para `fork`/`exec`/`waitpid` até haver
   equivalente. Gate: `tests/process.rs` + paridade.
4. `lsp`: remover dependência de `process_shim.c` usando `std::process` migrado;
   manter `lsp_shim.c` para I/O de sockets se necessário.
5. `encoding/jsonrpc`: migrar sobre `stdio` puro.
6. `build/cache`: migrar após L1–L2 (globais + genéricos no LLVM).

Critério de remoção de um shim: nenhum símbolo do shim é referenciado pelo
módulo migrado; `loi build --backend llvm` sem `--c-source` passa; teste de
paridade C11 ↔ LLVM por módulo; `cc -fsyntax-only stdlib/*_shim.c` continua
verde para os shims remanescentes.

## Fase B — tooling e bindgen

- Manter `--auto-c-source` opt-in; não tornar automático por padrão.
- Atualizar `tools/bindgen/bindgen.py` para marcar como "migrado" funções que
  ganharem lowering nativo no LLVM, evitando geração de shim para elas.
- Atualizar `website/server.mjs` e `tools/build_lsp_server.sh` quando um shim
  deixar de ser necessário.

## Riscos

- Paridade C11 ↔ LLVM é o único critério de aceitação; mudanças de ABI sem
  teste de paridade são proibidas.
- Remoção prematura de shim quebra `loi make` (caminho C11) e o LSP server.
- Sem `clang` no ambiente de CI local, testes LLVM são pulados; usar
  `tools/ci.sh` em ambiente com clang.

## Primeiro passo recomendado

Implementar L1 (intrinsics restantes) com um teste failing-first em
`tests/llvm.rs`, atualizar `LOI_SPEC.md` e `FRICTION.md`, rodar
`cargo test --test llvm` em ambiente com clang. Em seguida S2 (os).
