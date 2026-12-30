---
name: projeto-limpo
description: Verifica se a raiz do repositório tem apenas arquivos permitidos e se não há .loi, .c, .o, binários ou temporários soltos. Use antes de cada commit e no fim de cada fase.
---

# projeto-limpo

A raiz do repositório só pode conter os arquivos e diretórios da lista
permitida. Nada de `.loi`, `.c`, `.o`, `.exe`, binários, logs, caches ou
temporários soltos.

## Lista permitida

Arquivos na raiz:

- `AGENTS.md`
- `Cargo.toml`
- `Cargo.lock`
- `LICENSE-APACHE`
- `LICENSE-MIT`
- `README.md`
- `SINTAXE.md`
- `build.rs`
- `icon.svg`
- `.gitignore`

Diretórios na raiz:

- `.git`
- `.github`
- `.opencode`
- `benchmark`
- `development`
- `editors`
- `examples`
- `src`
- `stdlib`
- `target` (saída de build, ignorada pelo git)
- `tests`
- `tools`
- `vendor`
- `web`
- `website`

Tudo fora dessa lista deve ser removido ou movido para o diretório certo.

## Script

Rode da raiz:

```sh
bash .opencode/skills/projeto-limpo/verificar-raiz.sh
```

O script falha com código de saída 1 e lista cada entrada proibida. Saída 0
significa raiz limpa.

## Regras

- Antes de cada commit, rode o script.
- Não desative o script nem acrescente uma exceção sem atualizar a lista
  permitida aqui e em `AGENTS.md`.
- Artefatos de build (`target/`, `*.o`, `*.loi-cache`) não ficam soltos na
  raiz nem em `src/`, `stdlib/` ou `examples/`.
- Exemplos `.loi` ficam em `examples/`, `stdlib/`, `tests/abi/` ou
  `website/examples/`. Não na raiz.
