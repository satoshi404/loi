# Plano — bindings C nativos para Loi (sem shims)

Data: 2026-12-10. Status: proposta para decisão.
Documentos relacionados: `LOI_SPEC.md` §4.9, `SINTAXE.md` §15, `ROADMAP.md`,
`PROGRESS.md` (Known Bugs / Limitations), `PLAN_LLVM_SHIMS.md`,
`LOI_EVOLUTION_AUDIT.md` §2.5/§3.7/§3.8, `tools/bindgen/bindgen.py`,
`tests/bindgen.rs`, `vendor/{sdl2,raylib,sokol}/`.

## 0. Decisões aprovadas (2026-12-10)

- Estratégia: **D — híbrida** (ABI nativa + wrappers Loi; shim C só para
  irredutíveis).
- Configuração: **`bindings.json` por pacote + comando `loi bind`**.
- Regeneração: **`auto`** por padrão; `check`/`frozen` para CI.
- Primeira prova: **sdl2 + raylib**. `sokol` fica para depois porque é
  multi-módulo (`sokol_gfx`, `sokol_app`, ...), cada um com header e shim
  próprios, e exige um schema com lista de módulos.
- Referência de paridade: C11 é o oracle; o LLVM só entra na fase de remoção
  de shim depois da correção da ABI de agregados (§4.1).

## 1. Objetivo

Transformar o bindgen em um sistema de bindings de primeira classe:

1. `loi build app.loi` compila um programa que usa uma biblioteca C **sem**
   `--c-source`, sem `--cc-flag -I...` e sem `--cc-flag -l...` manuais.
2. A biblioteca é descrita uma vez (header, include dirs, defines, link,
   pkg-config, plataforma) e o build aplica essa configuração ao importar o
   pacote.
3. Nenhum shim C para o conjunto expressável: escalares, `ptr<T>`, slices com
   tamanho, `->`/`<->`, shape por ponteiro, `opaque`, `cstr`, callbacks
   escalares e retorno de ponteiro.
4. Shims C apenas onde o C não tem equivalente em Loi (variádicos reais,
   unions/bitfields, arrays inline até existir `[T; N]`, retorno de function
   pointer, records "unsafe" por valor).
5. Paridade C11 ↔ LLVM obrigatória para toda assinatura gerada.
6. Teste automático de layout, símbolos, regeneração e smoke por pacote.

Fora de escopo desta frente: traduzir *todo* header C para Loi, substituir o
linker, ou distribuir binários pré-compilados específicos de plataforma.

## 2. Diagnóstico verificado

### 2.1 O que já funciona sem shim

O compilador já tem a base necessária; o shim existe mais por conservadorismo
do gerador do que por falta de ABI:

| Recurso | Estado | Evidência |
|---|---|---|
| `ptr<T>` em parâmetro/retorno de `extern flow` | funciona no C11 | sonda com `ptr<i32>`, `ptr<Point>` e retorno `ptr<i32>` |
| `->`/`<->` em `extern flow` | já passa `&place` | `src/codegen.rs::order_call_args_with_snapshot` |
| shape por valor no C11 | funciona | sonda com `struct Point { i32, i32 }` |
| `opaque`, `cstr`, `callback` escalar | funciona | `LOI_SPEC.md` §4.9, `tests/bindgen.rs` |
| shape por ponteiro | funciona como `ptr<Shape>` | sonda `point_sum_ptr` |
| índice/`unsafe`/`protect` para ponteiros | funciona | `src/checker.rs::check_pointer_call` |

### 2.2 O que ainda exige shim ou está errado

1. **Slice em `extern flow`**: `<- xs: [T]` passa `LoiSlice` por valor; o C
   espera `T *`. O shim desempacota `xs.data`. Falta uma regra de ABI para
   externos (`pass: data`) ou wrapper em Loi.
2. **Shape por valor no LLVM**: o IR emite `%loi_t_Point` por valor; o clang
   espera a coerção da ABI (`i64` para `{i32,i32}`). Numa sonda real o C11
   imprimiu `7` e o LLVM imprimiu `3`. É um bug de ABI do backend LLVM, não do
   bindgen, e bloqueia bindings sem shim no backend preferido.
3. **Ponteiro + contagem**: o gerador mapeia `const T *items` + `int count`
   como um único `T` (shape) ou um único escalar. Exemplos reais gerados hoje:
   - `SDL_RenderFillRectsF(renderer, const SDL_FRect *rects, int count)` virou
     `<- rects: SDL_FRect` e o shim passa `&c_rects` — um elemento, não o array;
   - `SDL_GameControllerGetSensorData(..., float *data, int num_values)` virou
     `-> data: f32` e o shim copia **um** float.
   Isso é incorreto mesmo com shim. A correção é modelar o par
   `(T *, count)` como `[T]` e passar `data` + `len(items)`.
4. **Arrays inline em records**: `uint8_t data[16]` é expandido em
   `data_0..data_15`. Fiel em layout, ruim de usar. Depende de `[T; N]`.
5. **Retorno de ponteiro**: o gerador pula qualquer `T *` de retorno, mesmo
   quando `ptr<T>` já é expressável. A semântica de posse precisa ser decidida
   (raw, sem free automático).
6. **Ponteiro de ponteiro**: `ptr<ptr<T>>` já existe no tipo, mas o gerador
   pula `T **`.
7. **Shims por plataforma**: o shim inclui o header real e precisa ser
   recompilado; o `.loi` gerado em outra plataforma pode não casar com o
   `SDL_config.h` local.

### 2.3 Por que os shims existem hoje

O shim é gerado para quatro conversões:

- desempacotar `LoiSlice` em `(data, len)`;
- tirar/colocar endereço de shape (`memcpy` + `&`);
- copiar out params escalares;
- converter `mark`/enum e nomes de campos.

As três primeiras são expressáveis com `ptr<T>`, direções e uma regra de ABI
para slices. A quarta é layout-preserving e pode ser coberta por
`_Static_assert`, sem função C.

## 3. Opções de arquitetura

| Opção | Shims | Mudança principal | Esforço | Risco | Paridade LLVM |
|---|---|---|---|---|---|
| A. Wrappers Loi gerados | nenhum no caso comum | bindgen emite `extern` cru + wrapper Loi | médio | médio | direta |
| B. Diretivas de ABI no `extern flow` | nenhum | codegen faz a ponte (slice→data, shape→ptr) | médio-alto | médio | exige regra igual no LLVM |
| C. Shims C invisíveis | continua | metadata + build auto-liga o shim | baixo | baixo | exige `--c-source` no LLVM |
| D. Híbrida (A + B + C) | só irredutível | classificar o que é expressável | médio | médio | sim |
| E. Tradução total do header | nenhum | compilar AST C para tipos Loi nativos | muito alto | alto | sim |

### Opção A — wrappers Loi gerados

O bindgen emite:

```loi
// cru, ABI exata
open extern flow SDL_RenderFillRectsF_raw as SDL_RenderFillRectsF
    <- renderer: SDL_Renderer
    <- rects: ptr<SDL_FRect>
    <- count: i32
    => i32

// ergonômico, ainda em Loi
open flow SDL_RenderFillRectsF
    <- renderer: SDL_Renderer
    <- rects: [SDL_FRect]
    => i32
{
    unsafe {
        => SDL_RenderFillRectsF_raw(renderer, addr_of(rects[0]), rects.len as i32)
    }
}
```

- **Prós**: zero C gerado; funciona nos dois backends; legível/depurável; o
  wrapper resolve `ptr + count`, slices vazios, casts e nomes.
- **Contras**: uma chamada Loi a mais (pode ser inlined pelo backend); exige
  `slice_ptr`/`addr_of` seguro para slice vazio; código gerado usa `unsafe`.
- **Dependências**: `slice_ptr(xs)` ou `ptr_of(xs)`; `ptr<T>` em retorno de
  extern (já funciona no C11); paridade LLVM.

### Opção B — diretivas de ABI no `extern flow`

Adicionar atributos por parâmetro, por exemplo:

```loi
extern flow SDL_RenderFillRectsF
    <- renderer: SDL_Renderer
    <- rects: [SDL_FRect] with { c_pass: "data" }
    <- count: i32
    => i32
```

ou uma regra automática: em `extern flow`, `<- [T]` passa `T *` em vez de
`LoiSlice`, e `<- T` (shape) passa `T *` quando anotado.

- **Prós**: chamada direta, sem wrapper; assinatura pública já é a final.
- **Contras**: aumenta a superfície de atributos da linguagem; a regra precisa
  ser idêntica no C11 e no LLVM; não resolve o pareamento `(T*, count)` sozinho
  (o chamador continua passando `len` à mão); `<- T` por valor continua
  ambíguo (valor ou ponteiro) sem anotação.
- **Uso ideal**: camada de baixo nível gerada pelo bindgen, com wrapper Loi em
  cima quando a ergonomia importa. É a opção que mais se aproxima de "ABI
  nativa" sem shim.

### Opção C — shims C invisíveis

Manter o shim atual, mas:

- `vendor/<pkg>/bindings.json` registra `shim`;
- o build lê o metadata ao importar o pacote e adiciona o shim, os includes e
  as libs automaticamente;
- `--auto-c-source` deixa de ser opt-in para pacotes com metadata;
- o LLVM passa a aceitar shim automático (hoje `--auto-c-source` é rejeitado).

- **Prós**: entrega rápida, baixo risco, mantém as conversões exatas de hoje.
- **Contras**: não cumpre "deixar de depender de shims"; continua gerando C
  específico de plataforma; os bugs de mapeamento (`(T*, count)`) permanecem.

### Opção D — híbrida (recomendada)

1. **Camada ABI** (B): `ptr<T>`, `->`, e uma regra/anotação para slice em
   externo.
2. **Camada ergonômica** (A): wrappers Loi gerados para `(T*, count)`, slices,
   out arrays e defaults.
3. **Fallback** (C): shim C só para o que não é expressável; build auto-liga.
4. **Metadata** e testes valem para as três camadas.

- **Prós**: cobre 90%+ das APIs reais (SDL2, raylib, sokol), mantém o caminho
  seguro para o resto, e permite medir quanto ainda depende de shim.
- **Contras**: duas representações (crua e ergonômica) e um classificador;
  matriz de testes maior.
- **Critério de sucesso**: `skipped.txt` e o shim só contêm irredutíveis; as
  funções públicas comuns não têm shim.

### Opção E — tradução total do header

Compilar o AST C para tipos Loi nativos, incluindo unions, bitfields, arrays
flexíveis, variádicos e function pointers, como um `translate-c`.

- **Prós**: bindings realmente automáticos e completos.
- **Contras**: é um projeto de linguagem inteiro; exige representar construções
  que Loi rejeita hoje; risco alto de semântica sutil; não cabe nesta frente.

## 4. Arquitetura recomendada

### 4.1 Linguagem e backends (pré-requisitos)

1. **Corrigir a ABI de agregados em `extern flow` no LLVM.** Coerção como o
   clang: `{i32,i32}` → `i64`, `{float,float}` → `<2 x float>`, agregados
   maiores → memória/`byval` conforme a plataforma. Gate:
   `tests/ffi_abi.rs` com fixture C e paridade C11 ↔ LLVM.
2. **`slice_ptr(xs)` / `ptr_of(xs)`** (ou `xs.ptr`): obter `ptr<T>` do buffer
   sem indexar. Regra: seguro formar o ponteiro, `unsafe` para desreferenciar.
   Resolve slice vazio sem `addr_of(xs[0])`.
3. **`ptr<T>` como retorno de `extern flow`**: confirmar no checker, C11 e
   LLVM; documentar que é ponteiro cru (sem posse, sem free).
4. **Regra de ABI para slice em externo**: `<- [T]` passa `(data, len)` ou
   `data` conforme anotação; a mesma regra no C11 e no LLVM. Preferir a forma
   explícita `with { c_pass: "data" }` para não mudar o significado de `<- [T]`
   em flows Loi.
5. **`[T; N]` (arrays fixos)** — dependência para records fiéis e para não
   expandir `data_0..data_15`. Pode entrar depois, mas o plano de bindings deve
   assumir que arrays inline continuam expandidos até lá.
6. **`with { repr: "c" }` (opcional)**: shape que usa o tipo C real do header
   em vez do espelho `loi_t_X`. Só é necessário se quisermos field names
   idênticos ou chamadas inline/macro; para ABI de função não é preciso.

### 4.2 Bindgen

- **Modo `loi` (novo default)**: emite `extern flow` cru com `ptr<T>` e
  direções; emite wrappers Loi quando o pareamento `(T*, count)` ou slice
  melhora a API; emite `layout_check.c` e `symbol_check.c` (sem funções).
- **Modo `shim`**: comportamento atual, para irredutíveis e como fallback.
- **Modo `auto`**: classifica por declaração; cada skip leva motivo.
- **Pareamento ponteiro+contagem**: reconhecer `(const T *items, int count)`,
  `(T *items, int count)` e `(T *out, int count)`; gerar `[T]` com validação
  `count == len(items)` no wrapper (ou `count` explícito quando a API permite
  menos).
- **Arrays inline**: continuar expandindo até `[T; N]`, mas marcar no skip
  report que é uma expansão, não um skip.
- **Retorno `T *`**: mapear para `ptr<T>` com aviso de posse; `const T *` vira
  `ptr<T>` de leitura; `T **` vira `ptr<ptr<T>>` quando o header permitir.
- **Proveniência**: gravar hash dos headers, versão do clang, versão do
  bindgen e flags no metadata.

### 4.3 Configuração por pacote

`bindings.json` ao lado do `.loi` do pacote (mesma descoberta de
`vendor/<pkg>/` usada por `--auto-c-source`). JSON porque `serde_json` já é
dependência e o audit já usa o nome `bindings.json`; TOML fica como opção
futura.

O metadata é a **única** fonte de verdade para: headers, includes, defines,
libs, flags, modo do shim, testes e proveniência. O `.loi` gerado continua
sendo o contrato público; o metadata não é importado pelo programa.

### 4.4 Build

Ao resolver imports, para cada pacote com `bindings.json`:

1. aplica `include_dirs`, `defines` e `cc_flags` na compilação do C gerado e
   dos shims;
2. aplica `libs`, `lib_dirs`, `link_flags` no link, depois dos objetos;
3. resolve `system` via `pkg-config` (quando configurado) e `vendored` por
   caminhos relativos ao pacote;
4. valida frescor: hash do header + versão do clang/bindgen; em `--bind auto`
   regenera, em `--bind check` falha com diagnóstico, em `--bind off` usa o que
   existe;
5. deduplica libs e flags de pacotes transitivos preservando a ordem;
6. LLVM: aceitar shim automático via metadata (hoje rejeitado), mantendo
   `--c-source` explícito como override.

Precedência: CLI > `loi.toml` do projeto (opcional, overrides) >
`bindings.json` do pacote > descoberta do sistema.

### 4.5 Testes por pacote

- **`loi bind verify`**
  - compila `layout_check.c` com `-fsyntax-only` contra os headers reais:
    `sizeof`, `_Alignof` e `offsetof` de cada campo, incluindo arrays
    expandidos;
  - compila/liga `symbol_check.c`, que referencia o endereço de cada símbolo
    ligado, provando que libs e flags resolvem;
  - compara o `skipped.txt` regenerado com o commitado;
  - confere que todo `extern flow` do `.loi` tem símbolo no metadata.
- **`loi bind test`**: roda `vendor/<pkg>/tests/*.loi` com o pacote ligado,
  incluindo um smoke real (ex.: `SDL_GetVersion`, `InitWindow`/`CloseWindow`).
- **`loi bind generate --check`**: regenera em diretório temporário e falha se
  `.loi`, shim, `skipped.txt`, `layout_check.c` ou `symbol_check.c` mudarem.
- **Paridade ABI**: `tests/ffi_abi.rs` compila uma fixture C com `cc` e compara
  C11 ↔ LLVM para a matriz da §8.
- **CI**: `loi bind generate --check && loi bind verify --strict &&
  loi bind test` em `tools/ci.sh`.

## 5. Exemplo de `bindings.json`

```json
{
  "schema": 1,
  "package": "sdl2",
  "module": "sdl2",
  "bindgen": 1,
  "mode": "loi",
  "headers": ["include/SDL2/SDL.h"],
  "include_dirs": ["include", "include/SDL2"],
  "defines": ["SDL_DISABLE_IMMINTRIN_H"],
  "prefixes": ["SDL_"],
  "clang_flags": ["-target", "x86_64-unknown-linux-gnu"],
  "source": {
    "kind": "vendored",
    "pkg_config": null
  },
  "link": {
    "kind": "system",
    "libs": ["SDL2"],
    "lib_dirs": [],
    "link_flags": [],
    "cc_flags": []
  },
  "targets": {
    "linux-x86_64": {
      "include_dirs": ["include", "include/SDL2", "include/x86_64"],
      "defines": ["SDL_DISABLE_IMMINTRIN_H"]
    },
    "windows-x86_64": {
      "link": { "kind": "system", "libs": ["SDL2"] }
    }
  },
  "generated": {
    "loi": "sdl2.loi",
    "shim": null,
    "skipped": "skipped.txt",
    "layout_check": "sdl2_layout_check.c",
    "symbol_check": "sdl2_symbol_check.c"
  },
  "provenance": {
    "headers_sha256": "<hash>",
    "clang": "clang 21.1.8",
    "bindgen": 1
  },
  "tests": ["tests/smoke.loi"]
}
```

Para biblioteca do sistema sem binding vendorizado:

```json
{
  "schema": 1,
  "package": "curl",
  "source": { "kind": "system", "pkg_config": "libcurl" },
  "headers": ["curl/curl.h"],
  "link": { "kind": "system", "pkg_config": "libcurl" }
}
```

## 6. CLI proposta

```sh
loi bind add sdl2 --pkg-config sdl2 --prefix SDL_ --module sdl2
loi bind add raylib --header vendor/raylib/include/raylib.h \
    --include vendor/raylib/include --lib raylib
loi bind generate [pkg...] [--check] [--frozen]
loi bind verify [pkg...] [--strict]
loi bind test [pkg...]
loi bind list
loi bind clean

loi build app.loi --bind auto|check|off [--frozen]
```

- `add`: cria/atualiza `vendor/<pkg>/`, roda o bindgen e grava
  `bindings.json`.
- `generate`: regenera a partir do metadata; `--check` para CI; `--frozen`
  falha se header/versão mudarem.
- `verify`: layout + símbolos + skip report.
- `test`: testes do pacote.
- `build`: aplica o metadata automaticamente.

## 7. Fases

### Fase 0 — metadata e shims invisíveis (curta)

- parser de `bindings.json` + descoberta por import;
- aplicar includes/defines/libs/cc_flags/link_flags no build;
- `bindings.json` para sdl2, raylib e sokol;
- `loi bind generate --check`;
- gate: exemplos com SDL2/raylib compilam sem flags de FFI e sem
  `--c-source`.

Isso já resolve "configurar a biblioteca no build" e elimina o trabalho manual,
mesmo mantendo os shims atuais.

### Fase 1 — ABI e pré-requisitos

- coerção de agregados no LLVM + `tests/ffi_abi.rs`;
- `slice_ptr`/`ptr_of`;
- `ptr<T>` em retorno de extern (verificação e testes);
- regra/anotação `c_pass` para slice em externo;
- gate: matriz da §8 verde nos dois backends.

### Fase 2 — bindgen sem shim

- modo `loi` + wrappers Loi;
- pareamento `(T*, count)`;
- classificação e shim só para irredutíveis;
- `layout_check.c`/`symbol_check.c`;
- regerar sdl2/raylib; medir linhas de shim e skips;
- gate: `loi bind verify --strict`; exemplos reais sem shim; benchmark de
  tempo de build e de chamada.

### Fase 3 — descoberta de sistema e distribuição

- `pkg-config` (Linux/macOS) e overrides por plataforma;
- `loi bind add` completo, dependências transitivas, deduplicação;
- `--frozen`/lock para CI;
- documentação: `SINTAXE.md` §15, `LOI_SPEC.md` §4.9, `README.md` (Tooling),
  `website/docs.html`.

### Fase 4 — opcional

- portar o bindgen para Rust (remover Python);
- pré-compilar bindings por target (`.loi` + `.lmi`), sem distribuir `.a`;
- regeneração automática no import.

## 8. Matriz mínima de ABI

| Caso C | Assinatura Loi | C11 | LLVM |
|---|---|---|---|
| escalares | `<- a: i32 => i32` | ok | ok |
| out escalar | `-> out: i32` | ok | ok |
| inout escalar | `<-> x: i32` | ok | ok |
| slice + len | `<- xs: [i32] with { c_pass: "data" } <- n: u64` | a implementar | a implementar |
| shape por valor | `<- p: Point` | ok | **corrigir** |
| shape por ponteiro | `<- p: ptr<Point>` | ok | ok |
| retorno de ponteiro | `=> ptr<i32>` | ok | ok |
| `opaque` | `<- h: SDL_Window` | ok | ok |
| `cstr` | `<- s: cstr` | ok | ok |
| callback escalar | `<- f: callback(i32) => i32` | ok | ok |
| `T **` | `<- p: ptr<ptr<T>>` | testar | testar |
| variádico C real | shim | shim | shim |
| union/bitfield | shim | shim | shim |
| array inline | `[T; N]` (futuro) | expandido | expandido |

## 9. Riscos e mitigação

- **ABI silenciosa**: uma chamada com layout errado corrompe memória. Mitigar
  com `layout_check.c` obrigatório, `_Static_assert` e paridade C11 ↔ LLVM.
- **LLVM divergente**: nenhum binding novo entra sem o teste da §8.
- **Headers por plataforma**: `bindings.json` com overrides por target e
  regeneração no alvo; nunca reutilizar `.loi` de outra plataforma sem
  `layout_check`.
- **Shims irredutíveis**: manter o fallback e o `skipped.txt`; medir a
  cobertura para não prometer 100%.
- **Custo de manutenção do bindgen em Python**: opção de portar para Rust na
  Fase 4; até lá, `loi bind` encapsula a invocação e valida a versão.
- **Generated wrappers com `unsafe`**: revisar os padrões gerados (slice vazio,
  `count`, nulidade) e cobrir com testes; não deixar o usuário escrever
  `unsafe` para a API comum.

## 10. Decisões

Resolvidas em 2026-12-10:

1. **Estratégia de shim**: D — híbrida.
2. **Formato do metadata**: `bindings.json` + `loi bind`.
3. **Regeneração padrão**: `auto`; `check`/`frozen` para CI.
4. **Primeiro alvo de prova**: sdl2 + raylib.

Ainda em aberto:

1. **Ferramenta de geração**: manter Python nesta frente ou portar para Rust
   na Fase 1. Recomendação: manter Python até a Fase 2 fechar; portar depois.
2. **Schema para multi-módulo** (`sokol`): um `bindings.json` com lista de
   módulos ou um metadata por subpacote (`vendor/sokol/app/bindings.json`).
   Recomendação: um metadata por módulo, para manter a mesma descoberta por
   pacote.
3. **Wrappers gerados**: prefixo/sufixo dos símbolos crus (`_raw`, `_c`) e se
   os wrappers ficam `open` (sim, por enquanto) ou ganham um atributo de
   inline.
4. **Ponteiro de retorno**: `ptr<T>` puro ou um tipo `borrowed_ptr<T>` para
   deixar a posse explícita. Recomendação: `ptr<T>` agora, revisão depois.

## 11. Fase 0 — checklist de implementação

1. `src/bindings.rs`: structs `serde`, descoberta a partir dos módulos
   resolvidos, caminhos relativos ao diretório do pacote, merge de `targets`.
2. `src/main.rs`: descobrir bindings depois de `load_program_with_imports`;
   aplicar `-I`/`-D`/libs/link flags; incluir o hash dos `bindings.json` no
   `config_hash` **e** no manifesto. Sem isso, mudar uma flag reusa objeto
   velho. O manifesto precisa gravar `bindings: [{path, hash, flags}]` para o
   fast-path e para a invalidação.
3. `loi bind generate|check` em volta de `tools/bindgen/bindgen.py`.
4. `vendor/sdl2/bindings.json` e `vendor/raylib/bindings.json`.
5. `tests/bindings.rs`: descoberta, caminho relativo, merge de target, mudança
   de flag invalidando o objeto e build de exemplo sem flags de FFI.

Ordem sugerida: 1 → 4 → 2 → 5 → 3. O passo 2 é o único que toca o pipeline
incremental; os outros são isolados.

### 11.1 Status da Fase 0 (2026-12-10)

Concluído:

- `src/bindings.rs`: schema `bindings.json`, descoberta por módulo resolvido
  (diretório do módulo, layout `stdlib/<pkg>` e raízes `--lib-dir`), merge de
  `targets` por OS e `<os>-<arch>`, caminhos relativos ao pacote, hash do
  metadata + headers/shims e digest das flags.
- `vendor/sdl2/bindings.json` e `vendor/raylib/bindings.json` com includes,
  defines, shim e link.
- Integração no build C11 (single, multi-objeto, unity) e LLVM (single e
  multi): flags de compilação nos objetos/shims e link inputs depois dos
  objetos. O hash do metadata entra em `config_hash` e o manifesto grava
  linhas `binding <path> <hash>`.
- **`.a` real**: `link.archives` liga arquivos estáticos explicitamente depois
  dos objetos; `tests/bindings.rs` compila e arquiva uma biblioteca C de
  verdade com `cc`/`ar` e roda o executável resultante.
- `tests/bindings.rs`: descoberta, raiz explícita, merge de target, schema
  futuro, pacote vendorizado e mudança de flag invalidando objetos/relink.
- `loi bind generate [PKG...] [--check]` e `loi bind list`: regeneram a partir
  do `bindings.json` (headers, includes, defines, clang flags, prefixos, shim,
  skipped), escrevem `.loi`/shim/skipped de forma reproduzível (sem caminhos
  absolutos nem linha de comando) e comparam byte a byte em `--check`.
- `--reproducible` no bindgen; `tools/gen_bindings.sh` usa o modo reproduzível
  para raylib e SDL2.

Pendente nesta fase:

- `bindings.json` para `sokol` (que exige schema multi-módulo).
- Regeneração automática/frescor por header no build; por enquanto o hash do
  metadata invalida o build, mas a regeneração é explícita.
- `pkg-config` (planejado para a Fase 3); os campos são parseados, mas o build
  usa apenas os caminhos e flags explícitos.
