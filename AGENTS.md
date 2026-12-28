# AGENTS.md — Loi

Loi é uma linguagem de sistemas compilada em Rust. Este repositório contém o
compilador, o backend C11 de referência e a biblioteca padrão.

## Leia primeiro

1. `README.md` — visão geral e estado atual.
2. `SINTAXE.md` — superfície canônica da linguagem.
3. `development/DECISIONS.md` — decisões e porquês.
4. As skills em `.opencode/skills/`:
   - `projeto-limpo` — raiz limpa e sem restos de build.
   - `dividir-modulos` — limites de arquivo e função, donos únicos.
   - `testar-sempre` — verificação obrigatória depois de cada mudança.

## Direção do backend

- O backend **C11** é o caminho ativo de evolução e o oráculo semântico.
- A evolução do backend **LLVM está pausada**. Não implemente recurso novo nos
  dois backends. Primeiro o C11 fica completo; depois o LLVM é elevado à
  paridade (decisão de 2026-12-28 em `development/DECISIONS.md`).
- O LLVM continua no contrato e nos testes existentes; não remova nem quebre o
  que já funciona nele.

## Regras de trabalho

- Branch de trabalho: `reconstrucao`. Commits pequenos, um assunto por commit.
- Mover código e mudar lógica nunca vão no mesmo commit.
- Uma fase por vez. No fim de cada fase, mostre o relatório e pare.
- **Verifique antes de afirmar.** Rode o comando e mostre o resultado.
- Nunca apague, ignore ou enfraqueça um teste para ele passar.
- Achou um bug? Registre `// TODO(bug): ...` e avise. Não corrija no meio da
  refatoração.
- Não altere sintaxe, semântica, CLI ou comportamento sem decisão registrada.
- Cada fase e cada commit rodam a skill `testar-sempre`.

## Fatos do projeto

- Rust (edition 2024), `rust-version = 1.88`, apenas biblioteca padrão nas
  dependências de teste.
- Build: `cargo build`. Testes: `cargo test --no-fail-fast`.
- Lint: `cargo clippy --all-targets`. Formatação: `cargo fmt --check`.
- Entrada: `src/main/mod.rs`; biblioteca: `src/lib.rs` + `src/<área>/mod.rs`.
- Testes de integração: `tests/`. Exemplos: `examples/`.
- CLI principal: `loi check`, `loi build`, `loi gen`, `loi fmt`, `loi lsp`,
  `loi complete`, `loi semantic-info`, `loi init`, `loi make`, `loi bind`.
- Palavras canônicas: `shape`, `mark`, `choice`, `flow`, `open`, `sealed`,
  `<-`, `->`, `<->`, `=>`, `mut`, `give`, `clone`, `is`. Não reintroduza
  `interface`, `enum`, `union`, `fun`, `let`, `var`, `visible`, `hidden`,
  `out`, `inout`, `move`, `copy`, `return` nem `[]T`.
- `--emit-asm` continua desabilitado: backend x86-64 é rascunho.

## Modularização

- Arquivo acima de 800 linhas ou função acima de 100 linhas deve ser dividido
  por responsabilidade. Detalhes na skill `dividir-modulos`.
- Um diretório por responsabilidade; `mod.rs` só declarações e API pública.
- Testes unitários em arquivo próprio ao lado do código.
- Um conceito tem um único dono. Estenda o módulo dono; não copie a lógica.

## Documentação no código

- Explicação de implementação fica no código: `//!` no topo do módulo e `///`
  nos itens públicos. Comente o porquê e os limites, não a linha.
- Pendência: `// TODO(área): o que falta e por quê` no local exato.
- O que não tem local no código fica em uma seção curta do `README.md`.
- Decisão de arquitetura ou comportamento vai para `development/DECISIONS.md`
  (linha curta com link para `development/decisions/AAAA-MM.md`).
- Mantenha: `README.md`, `SINTAXE.md`, `AGENTS.md`, as licenças e
  `development/DECISIONS.md`. Não crie outro `.md` na raiz.

## Estado de base (Fase 0, 2026-12-28)

- `cargo build`: OK. `cargo clippy --all-targets`: 80 warnings, sem erros.
- `cargo fmt --check`: falha pré-existente em `src/imports.rs:136`.
- `cargo test --no-fail-fast`: 48 suítes ok, 23 falhando (pré-existentes).
- Backend C: ~40 exemplos passam. Backend LLVM: não validado neste ambiente
  (sem `clang`).
- A lista completa está na skill `testar-sempre`.
