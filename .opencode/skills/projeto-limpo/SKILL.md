---
name: projeto-limpo
description: Verifica se a raiz do repositório tem apenas arquivos permitidos e se não há .loi, .c, .o, binários ou temporários soltos. Use antes de cada commit e no fim de cada fase.
---

# projeto-limpo

A raiz do repositório é verificada por `bash .opencode/skills/projeto-limpo/verificar-raiz.sh`
(passo `raiz` de `tools/ci.sh`); a lista permitida está no script.

## Regras

- Não desative o script nem acrescente uma exceção sem atualizar a lista
  permitida no script e em `AGENTS.md`.
- Artefatos de build (`target/`, `*.o`, `*.loi-cache`) não ficam soltos na
  raiz nem em `src/`, `stdlib/` ou `examples/`.
- Exemplos `.loi` ficam em `examples/`, `stdlib/`, `tests/abi/` ou
  `website/examples/`. Não na raiz.
