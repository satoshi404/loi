---
name: dividir-modulos
description: Divide arquivos acima de 800 linhas e funções acima de 100 linhas por responsabilidade, com um dono único por conceito e testes unitários em arquivo próprio. Use ao modularizar qualquer arquivo do compilador.
---

# dividir-modulos

Arquivo acima de **800 linhas** ou função acima de **100 linhas** deve ser
dividido por responsabilidade. Não é regra de estilo: é limite de manutenção.

## Como dividir

- Um diretório por responsabilidade: `src/<area>/<responsabilidade>/`.
- `mod.rs` contém só declarações de módulo, `pub use` e a API pública. Sem
  lógica.
- O código de cada responsabilidade fica em um arquivo próprio.
- Testes unitários ficam em arquivo próprio ao lado do código
  (`testes.rs` ou `<arquivo>_testes.rs`), não dentro do arquivo de produção.
- Uma função acima de 100 linhas é dividida em funções menores com nome claro,
  uma responsabilidade por função.

## Dono único

- Cada conceito tem um único dono. Se precisa da mesma lógica em outro lugar,
  estenda o módulo dono e reutilize.
- Não copie, espelhe ou reimplemente uma análise, tabela, parser ou helper.
- Se o dono não tem a resposta, acrescente nele; não crie uma cópia local.

## Fluxo de trabalho

1. Mostre o plano de divisão antes de mover código.
2. Mova **uma responsabilidade por commit**.
3. Em cada commit, não mude lógica junto com a movimentação. Se achar um bug,
   registre `// TODO(bug): ...` e avise.
4. Rode a skill `testar-sempre` depois de cada commit.
5. No relatório, mostre linhas antes e depois.

## Ordem da Fase 3

`src/main/mod.rs`, `src/checker`, `src/llvm`, `src/codegen`, `src/const_eval`,
`src/parser`, depois o resto. O `main` deve ficar apenas com a leitura dos
argumentos e a chamada do driver.

## Verificação

O script abaixo lista arquivos acima de 800 linhas e funções acima de 100
linhas (heurística por chaves). Use como guia, não como substituto da revisão.

```sh
bash .opencode/skills/dividir-modulos/verificar-limites.sh
```

O comando sai com código 1 se encontrar violação. Não enfraqueça o limite nem
adicione exceções sem registrar a decisão.
