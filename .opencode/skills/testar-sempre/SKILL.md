---
name: testar-sempre
description: Verificacao obrigatoria apos cada implementacao. Roda fmt, clippy, testes e exemplos, e compara com a linha de base da Fase 0. Use em todo commit e no fim de cada fase.
---

# testar-sempre

Depois de cada implementação, rode as verificações e compare com a linha de
base. Não diga que algo funciona sem rodar o comando e mostrar o resultado.

## Comandos

```sh
cargo fmt --check
cargo clippy --all-targets
cargo test --no-fail-fast
bash tools/verificar_exemplos.sh
```

`cargo test` para no primeiro erro por padrão; use `--no-fail-fast` para
comparar todas as suítes.

## Linha de base (Fase 0, 2026-12-28)

- `cargo build`: OK. Warnings conhecidos: `c_pass` não lido em
  `src/checker/mod.rs`; dependência `chrono` não usada em `Cargo.toml`.
- `cargo fmt --check`: falha pré-existente em `src/imports.rs:136`.
- `cargo clippy --all-targets`: 80 warnings, sem erros.
- `cargo test --no-fail-fast`: 48 suítes ok, 23 falhando:
  `base64`, `bindings`, `build_cache`, `build_exec`, `build_graph`,
  `build_make`, `build_model`, `build_phase6`, `build_phase7`,
  `build_phase8`, `build_task`, `cli`, `docs`, `duplicate_shim_link`,
  `errors`, `front4_make`, `handles`, `jsonrpc`, `lib`, `lsp`, `packages`,
  `process`, `stdio`.
- Backend C: ~40 exemplos passam; falhas são exemplos de erro, vendor ausente
  ou shim removido.
- Backend LLVM: não validado neste ambiente (sem `clang`; só `gcc`).

## Regras

- Compare o resultado com a linha de base. Uma falha nova é regressão e deve
  ser corrigida antes do commit.
- Nunca apague, ignore ou enfraqueça um teste para passar.
- Comportamento novo exige teste novo.
- Bug achado durante refatoração: `// TODO(bug): ...` e aviso ao usuário. Não
  corrija no meio.
- No relatório do commit/fase, escreva o comando exato e o resultado.

## Exemplos

O script `tools/verificar_exemplos.sh` compila todos os `examples/*.loi` nos
backends C e LLVM e salva o resultado em `target/exemplos-baseline.txt`.
Compare com o resultado anterior; só é aceitável diferença explicada.
