# Loi — inventário de limitações e roadmap de reestruturação

Este documento é a fonte de trabalho para a sequência de frentes aprovadas pelo usuário em
2026-11-29. Ele complementa — não substitui — `PROGRESS.md` (estado histórico),
`SINTAXE.md` (superfície canônica) e `CONTRACTS.md` (contratos verificáveis).

## Decisões de direção (2026-11-29)

1. **Editor Flow é legado.** O editor de texto Flow (`/root/flow`, `/sdcard/flow`,
   registros `FASE 1..7` do editor) não faz parte deste repositório. Seus registros
   históricos foram movidos para `development/LEGACY_FLOW.md`. A palavra-chave
   `flow` da linguagem **permanece** — ela é a sintaxe canônica das funções.
2. **LLVM é o backend principal; C11 permanece como oracle.** O backend C11 continua
   disponível para differential testing e ABI de referência. A migração da
   biblioteca para Loi puro (sem `_shim.c`) será feita por módulo, com equivalência
   observável verificada contra C11 antes de cada remoção.
3. **Uma frente por vez, com validação.** Cada frente termina com gate de testes e
   relatório antes da próxima começar.
4. **`lib/` passa a ser `stdlib/`.** A pasta da biblioteca e todas as referências
   de caminho foram renomeadas. Grafias antigas (`--lib-dir`, `LOI_LIB_DIR`,
   `LOI_TOOLCHAIN_LIB`) são mantidas como aliases; as novas (`--stdlib-dir`,
   `LOI_STDLIB_DIR`, `LOI_TOOLCHAIN_STDLIB`) são preferidas em documentação e
   exemplos.

## Frente 1 — estrutura e legado (concluída, com dívida de gate herdada)

- [x] Inventariar 900 referências a `lib/` em 141 arquivos.
- [x] Mover `lib/` → `stdlib/` e atualizar 904 referências em 163 arquivos de
      compilador, testes, docs, website, exemplos, ferramentas e assets embutidos
      do LSP. Aliases `--lib-dir`, `LOI_LIB_DIR` e `LOI_TOOLCHAIN_LIB` continuam
      aceitos; `--stdlib-dir`, `LOI_STDLIB_DIR` e `LOI_TOOLCHAIN_STDLIB` são as
      grafias preferidas.
- [x] Arquivar registros do editor Flow em `development/LEGACY_FLOW.md`. A
      palavra-chave `flow` da linguagem permanece intacta.
- [x] Gate estático: nenhum `lib/` residual, shims C com sintaxe válida e
      `python3 tools/sync_examples.py --check` limpo.
- [x] Gate Rust: `cargo check --all-targets` e `cargo test --all-targets`
      saíram com exit 0; os diffs novos da renomeação passam em `cargo fmt`.
- [x] Dívida preexistente (não introduzida aqui): `cargo fmt --all -- --check` e
      `cargo clippy --all-targets -- -D warnings` falhavam no mesmo conjunto de
      linhas de `HEAD`; foi quitada na Frente 2 com formatação e duas correções
      triviais em `checker.rs` / `lsp_info.rs`. Ver `PROGRESS.md`.

### Achado da frente 1 (resolvido na frente 2)

`stdlib/encoding.loi` importava `encoding/base64.loi`, mas o arquivo não existia
nem em `HEAD`, embora `stdlib/README.md` e `tests/base64.rs` o descrevessem. A
implementação em Loi puro foi adicionada na Frente 2.

## Frente 2 — stdlib modular sem shims C (em andamento)

Fronteira atual: `process`, `lsp`, `encoding/jsonrpc` e `build/cache` continuam
dependentes de `_shim.c` ou de recursos ainda fora do subconjunto LLVM
(globais, genéricos, `Vec<[u8]>`, `guard`). `env`, `file`, `stdio`, `net`,
`time` e `base64` já constroem com `--backend llvm` sem `--c-source`. Os shims
restantes permanecem no caminho C11 de compatibilidade/oracle.

### Concluído nesta frente

- [x] `stdlib/encoding/base64.loi` implementa RFC 4648 inteiramente em Loi,
      com `base64_encode` / `base64_decode` e os aliases `base64::encode` /
      `base64::decode`; `stdlib/base64.loi` é a fachada de compatibilidade.
      Sem C shim; testes de round-trip, vetores e entrada inválida em
      `tests/base64.rs`.
- [x] `clock_time` e `sleep_ms` são intrinsics registrados no checker, no
      gerador C11 e no emissor LLVM. `stdlib/os/time.loi` deixou de depender de
      `loi_os_unix_time` / `loi_os_sleep_ms`, e essas funções saíram do shim.
      `tests/llvm.rs` cobre paridade C11 ↔ LLVM sem `--c-source`.
- [x] O backend LLVM define os externs de `stdio`, `env`, `file` e `net`
      diretamente em IR. Cada módulo tem teste de paridade C11 ↔ LLVM sem
      `--c-source` em `tests/llvm.rs`; `cc`, `clang` e o linker do sistema são
      usados apenas para montar os binários de teste.
- [x] `->` e `<->` passam a seguir a ABI C11 de ponteiro no LLVM, inclusive para
      shapes escalares: o chamado pode substituir o valor inteiro ou escrever um
      campo e o chamador vê a mudança. `tests/llvm.rs` cobre os dois casos.
      Bindings tipados sem inicializador viram valor zero e podem ser alvo de
      `->`.
- [x] A direção antiga "C11 é o production path" foi resolvida: LLVM é o
      backend preferido para programas novos; C11 continua como default,
      oracle semântico e caminho de compatibilidade. `SINTAXE.md`,
      `website/docs.html`, `LOI_SPEC.md`, `FRICTION.md` e `AGENTS.md` refletem
      essa decisão.
- [x] Superfície documentada em `development/LOI_SPEC.md`, `SINTAXE.md`,
      `website/docs.html`, `stdlib/README.md`, `examples/package_os.loi` e
      `examples/package_encoding.loi`.
- [x] `.gitignore` passa a incluir explicitamente `stdlib/**/*.loi`, para que
      novos módulos da biblioteca não fiquem invisíveis ao controle de versão.

### Pendente para fechar a frente

- [ ] Substituir os `extern flow` de `process`, `lsp`, `jsonrpc` e `build/cache`
      ou aceitar que permanecem no caminho C11; hoje o LLVM ainda rejeita
      globais, genéricos não resolvidos, `guard` e slices de elementos
      compostos usados por eles.
- [ ] Garantir `loi build --backend llvm` sem `--c-source` para esses módulos,
      com teste de paridade C11 ↔ LLVM por módulo migrado.
- [x] Revisar `tests/lib.rs` e os testes de playground/LSP após a migração:
      `cargo test --all-targets` passou com 57 suítes e 821 testes.

Critérios de aceitação originais — nenhum `_shim.c` necessário para
`loi build --backend llvm`, shims apenas no caminho C11 e `tests/lib.rs` verde —
**ainda não foram integralmente atendidos**. Não iniciar a Frente 3 sem decisão
explícita do usuário sobre como dividir o trabalho restante.

## Frente 3 — backend LLVM completo (concluída em 2026-11-30)

- [x] `shape` com campos escalares/slices de layout fixo, defaults e zero-init;
      `->` / `<->` com a ABI C11 de ponteiro para o lugar do chamador.
- [x] `mark` como `i32`, `choice` como `{ i32 tag, [N x iW] payload }` com
      construtor, `is`, payload checado e globais constantes de todos os payloads
      escalares.
- [x] Globais de file scope com o mesmo avaliador constante do C11, incluindo
      inteiros, floats, marks, choices, slices e shapes.
- [x] `foreach` com `loi_index`, `<-` / `<->`, e `guard` com releases LIFO e
      desempilhamento em `break` / `continue`.
- [x] `printf`, `read_line`, file I/O, `fmod`, callbacks escalares, `opaque`,
      `extern flow` com assinaturas LLVM, clonagem de slices aninhados e
      comparação estrutural `Eq`/`Ord` via helpers próprios.
- [x] `format` e `fmt::` em LLVM com o mesmo parser de template do C11 e
      `snprintf`; `examples/recent_features.loi` desbloqueado.
- [x] `--c-source` explícito com detecção de símbolos já fornecidos pelo C, sem
      duplicar helpers; `--auto-c-source` continua rejeitado.
- [x] Paridade C11 ↔ LLVM verificada nos exemplos aplicáveis e registrada em
      `PROGRESS.md`. Exemplos dependentes de raylib/áudio e arquivos
      complementares sem `main` permanecem fora do inventário standalone.

Ainda fora do subconjunto LLVM, com diagnóstico explícito: chamadas indiretas,
genéricos não resolvidos, variádicos declarados pelo usuário, callbacks com
slices ou assinaturas aninhadas, callbacks/opaque handles/recursivos como
elemento de slice, shapes com callbacks, `Code` não constante em globais e
intrinsics sem lowering. `build --backend llvm` continua single-file,
executable-only e rejeita os modos de emissão do C11; `gen --emit-llvm-ir`
continua disponível. Esses pontos são dívida conhecida, não regressão da frente.

## Frente 4 — exemplos substanciais (concluída em 2026-11-30)

Substituir exemplos fragmentados por um conjunto pequeno e executável:

- [x] `examples/std_collections.loi` — `Vec<T>`, `IntMap<V>`/`StrMap<V>` (não
      existe `Map<K,V>` genérico), `Option<T>`, `Result<T,E>`, bounds e `protect`.
- [x] `examples/std_text.loi` — bytes UTF-8, `format`, builder/parser JSON sem
      shims.
- [x] `examples/std_io.loi` — arquivos, stdin/stdout, linhas e `guard`.
- [x] `examples/meta_code.loi` — `quote`/`unquote`/`splice` com `comptime`.
- [x] `examples/contracts.loi` — ownership, `view`, `give`/`clone` e quatro
      goldens de violação em `tests/errors/contracts_*.loi`.

Cada exemplo passa em `loi check`, nos builds C11 e LLVM com
stdout/stderr/exit idênticos, e em `loi make`. Como `loi check` não tem flag de
backend, a paridade é provada pelos dois builds e pelo teste de comparação;
`loi make` usa apenas o caminho C11. A inicialização manual dos mapas evita
`alloc(-> m.keys, ...)` nos construtores, que o LLVM rejeita; a correção do
pipeline multi-objeto para instâncias genéricas também foi necessária para
`loi make` (ver `DECISIONS.md` e `PROGRESS.md`).

## Frente 5 — limitações semânticas

Status após o fechamento (2026-12-01):

1. **Capacidade de slice:** RESOLVIDO — `xs.len` acima da capacidade trap em
   C11/LLVM via tabela lateral; ver `CONTRACT-PROT-003` e `DECISIONS.md`
   2026-11-30.
2. **Escape interprocedural:** RESOLVIDO para o caso de alocação — resultados de
   callees com `unguarded_allocations` que contêm slice herdam a região do
   chamador, e a escrita `<->` de uma alocação é checada no sítio da chamada
   (`src/checker.rs`, `CONTRACT-PROT-002`). O resto da análise de `protect`
   continua lexical por decisão de projeto.
3. **Taint via `<->`:** RESOLVIDO — o resumo de efeitos do callee
   (`writes`/`inits`/`moves`) decide quais parâmetros `<->` recebem a alocação;
   ver `CONTRACT-PROT-002`.
4. **Ownership whole-path:** DECISÃO ACEITA — inicialização de qualquer campo
   inicializa o valor inteiro e loops são tratados como possivelmente zero
   vezes; ver `CONTRACT-OWN-003`.
5. **Comptime:** RESOLVIDO — comparação estrutural de slices, shapes, marks e
   choices, e `unquote` aceita todos esses valores (`src/const_eval.rs`). Os
   limites de 1M passos / 64 chamadas permanecem como proteção anti-divergência.
6. **Genéricos:** profundidade máxima 64 permanece como proteção; templates não
   usados continuam checados com `i32` para validar o corpo. A convenção de
   release para recursos genéricos está resolvida (`OPEN-07`).

## Inventário rápido de outras limitações

- **Linguagem:** sem ponteiros, arrays gerais, `nil`, `void` geral, inferência de
  tipos, métodos/herança em `shape`, tipos recursivos por valor, variádicos
  próprios (`SINTAXE.md:69-86`, `:103`, `checker.rs:928-975`).
- **Aritmética:** signed trap / unsigned wrap; `as` trunca sem checagem; literal
  inteiro padrão `i32`; `%` só inteiros; traps sem recuperação
  (`PROGRESS.md:2148-2176`).
- **I/O:** sem diretórios/seek; `printf` exige literal e rejeita `*`; `format`
  e `fmt::` agora funcionam nos dois backends; leituras alocam em `protect` e
  não escapam (`PROGRESS.md:2208-2218`, `checker.rs:3736`, `format.rs:113-141`).
- **FFI:** callbacks input-only, ABI reduzida, sem unions/bitfields/arrays fixos/
  ponteiro-para-ponteiro; `argv` sem tipo FFI-safe (`FRICTION.md:640-674`).
- **Ferramentas:** `--emit-asm` rejeitado, IR textual é rascunho, playground sem
  sandbox, bindgen conservador (`main.rs:501-504`, `codegen.rs:4761-4821`,
  `website/README.md:85-87`).
- **Contratos:** os contratos em aberto de `CONTRACTS.md` foram fechados na
  Frente 5 (2026-12-01): `PROT-002`, `OPEN-02`, `OPEN-05`, `OPEN-06` e
  `OPEN-07`. As limitações restantes são as listadas acima e nos itens de
  design em aberto de `PROGRESS.md`.

> Nota: algumas entradas antigas de `PROGRESS.md` descrevem como ativos itens já
> corrigidos (por exemplo AUD-014, `mark` como argumento direto). A fonte de
> verdade para esses casos é `CONTRACTS.md` e a suíte de testes.
