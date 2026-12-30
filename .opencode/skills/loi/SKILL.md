---
name: loi
description: Use ao ler ou escrever qualquer arquivo `.loi`: sintaxe, ownership, `protect`, erros, módulos, limitações conhecidas e erros comuns de quem vem de Rust ou C.
---

# loi

`SINTAXE.md` é a referência canônica. Em dúvida, consulte `SINTAXE.md` antes de
inventar sintaxe. Os blocos `loi` desta skill são programas completos e são
verificados por `tests/skill_loi.rs` com `loi check`.

## Forma básica

- `flow` é função. `=>` devolve valor. `<-` lê, `->` escreve, `<->` lê e escreve.
- `x <- v` é imutável; `mut x: T <- v` é mutável. Genéricos sempre escrevem os
  argumentos de tipo: `Vec<i32>`, `sum<i32>(xs)`.
- `shape` é produto, `mark` é etiqueta finita, `choice` é união com payload.
  `open` exporta; `sealed` (padrão) esconde.
- `if`, `while` e `for` usam `and`, `or` e `not`. O `for` aceita `0..n` e
  `for <- x in xs` / `for <-> x in xs`.
- `//` comenta. Não existem `let`, `var`, `return`, `enum`, `struct`, `union`,
  `fun`, `interface` nem `[]T`.

```loi
shape Point { x: i32, y: i32 }
mark Color { Red, Green }
choice Value { Int: i32, Flag: bool }

open flow add
    <- a: i32
    <- b: i32
    => i32
{
    => a + b
}

open flow main
    => i32
{
    p <- Point { x: 1, y: 2 }
    c <- Color.Green
    v <- Value.Int(add(p.x, p.y))
    mut total: i32 <- v.Int
    if c == Color.Green and total > 0 {
        total += 1
    }
    => total
}
```

## Ownership e `protect`

- Escalares copiam sozinhos. Compostos com slice movem.
- `give(x)` transfere o dono e deixa `x` morto. `clone(x)` duplica em
  profundidade; se houver slice, aloca e exige `protect`.
- `protect { ... }` é o dono da arena. `alloc(-> xs, T, n)` e `clone` só são
  legais ali. Nada alocado escapa do bloco. Não existe `free`, `defer` nem
  destrutor.
- `<-` parâmetro é view de leitura. `view(xs, inicio, fim)` é subslice sem
  cópia e empresta `xs` até o fim do escopo.
- `guard x <- recurso { ... }` chama `<shape>_release(<-> x)` em toda saída.
  `protect` cuida só de memória; `unsafe { ... }` libera operação de memória,
  mas não substitui `protect`.

```loi
open flow main
    => i32
{
    mut count: u64 <- 0
    protect {
        mut xs: [u8]
        alloc(-> xs, u8, 4)
        xs[0] = 7
        owned <- clone(xs)
        moved <- give(owned)
        part <- view(xs, 0, 2)
        count = moved.len + part.len
    }
    if count == 6 {
        => 0
    }
    => 1
}
```

## Erros e diagnóstico

- Rode `loi check arquivo.loi`. Para scripts, use `--error-format short` ou
  `--error-format json` e `--color never`.
- Não há exceções. `panic("mensagem\n")` aborta em runtime. `Option<T>` e
  `Result<T, E>` são biblioteca (`stdlib/core.loi`), não sintaxe.
- Avisos (como variável não usada) não fazem `loi check` falhar; erros fazem.

## Módulos

- Cada arquivo `.loi` é um módulo. `import "caminho.loi"` ou `import std::fmt`
  liga o módulo; use `modulo::item` para acessar.
- Só itens `open` saem do módulo; `sealed` é o padrão. `open import` reexporta
  os itens públicos.
- Não há prelúdio implícito. Importe o que usar, por exemplo
  `import "stdlib/std.loi"`; `main` e intrínsecos são sempre visíveis.

## Limitações conhecidas

- Não há `void` geral, ponteiros, arrays como valor de primeira classe nos
  backends, métodos, herança, sobrecarga, closures nem literais de caractere.
- Arrays fixos `[T; N]` são aceitos pelo parser e pelo checker, mas o C e o LLVM
  ainda não os implementam.
- Payload de `choice` só aceita escalar, `bool`, `mark` ou shape sem slice; não
  há `choice` genérica.
- Strings são `[u8]`; `print` escreve os bytes e não adiciona `\n`.
- C11 é o backend ativo. LLVM está pausado e cobre só um subconjunto. O backend
  x86-64 (`--emit-asm`) é rascunho e está desabilitado.

## Erros comuns de quem vem de Rust ou C

| Você escreveu | Escreva em Loi |
|---|---|
| `fn f(...) { ... }` | `flow f ... { ... }` |
| `let x = v;` / `let mut x = v;` | `x <- v` / `mut x <- v` |
| `return v;` | `=> v` |
| `struct` / `enum` / `union` | `shape` / `mark` / `choice` |
| `&&`, `\|\|`, `!` | `and`, `or`, `not` |
| `move(x)` / `clone(x)` de Rust | `give(x)` / `clone(x)` |
| `String` / `&str` | `[u8]` |
| `out x` / `inout x` / `return T` | `-> x` / `<-> x` / `=> T` |
| `f(out x)` / `f(inout x)` | `f(-> x)` / `f(<-> x)` |
| `(T)x` | `x as T` |
| `T x = v;` | `x: T <- v` |
| `[]T` | `[T]` |
| `free(p)` / `defer` | fim do `protect` / `guard` |
| ponteiros e `NULL` | não existem; use slices e `mark`/`choice` |
