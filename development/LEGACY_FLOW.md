# Editor Flow — registros históricos (legado)

Este arquivo contém os registros do **editor de texto Flow** (aplicação separada,
antigamente em `/root/flow` e `/sdcard/flow`). Ele **não faz parte** do compilador
Loi. A palavra-chave `flow` da linguagem é canônica e não é legado.

Movido de `development/PROGRESS.md` e `development/DECISIONS.md` em 2026-11-29.

## PROGRESS.md

- **Flow — FASE 7, segunda etapa: `Ctrl+P` abre a completion (`2026-11-28`):**
  `src/input/keymap.loi` passou a ter `completion_next` e `completion_previous`:
  os dois abrem o popup quando não há seleção e apenas navegam quando ele já
  está visível. Isso removeu quatro ramificações duplicadas em insert/normal e
  cumpre o que o README já documentava para `Ctrl+N` / `Ctrl+P`. Failing-first:
  `tests/keyboard.sh` desliga o LSP e o auto-completion, digita `a` e pressiona
  `Ctrl+P`; com o binário anterior falhou `Ctrl+P nao abriu o popup de
  completion`, exit 1. Uma primeira asserção com a cor da tabline foi
  descartada porque passava antes da mudança; o teste final exige o texto
  `palavra do buffer`, que só aparece no popup de palavras locais. Arquivos:
  `flow/src/input/keymap.loi`, `flow/tests/keyboard.sh`,
  `development/DECISIONS.md`, `development/PROGRESS.md`. Verificação:
  `cd /root/loi/flow && LOI_BUILD_REBUILD=1 ../target/debug/loi make` →
  `[make] building flow (exe, debug)`, exit 0;
  `FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/keyboard.sh`,
  `sh tests/semantic.sh` e `sh tests/smoke.sh` → `flow: keyboard tests OK`,
  `flow: semantic tests OK`, `flow: smoke tests OK`;
  `EDITOR=/root/flow/output/flow ... sh tests/keyboard.sh` e
  `FLOW_EDITOR=/root/flow/output/flow ... sh tests/semantic.sh` → ambos OK.
  Rust: `cargo fmt --all -- --check` sem saída, `cargo clippy --all-targets --
  -D warnings` → `Finished dev profile`, `cargo test --all-targets` → **56
  suítes, 809 passed, 0 failed, 0 ignored**, exit 0
  (`/tmp/opencode/loi-cargo-test-fase7-ctrlp-final.log`);
  `git diff --check` sem saída e `python3 tools/sync_examples.py --check` →
  `website/examples is in sync`. Fontes/tests e binário final sincronizados em
  `/root/flow` e `/sdcard/flow`: `md5sum` dos três executáveis →
  `eca73c882d792965c1029fa32865efe8`. **IMPLEMENTADO** para abertura e
  navegação simétricas de `Ctrl+N` / `Ctrl+P`; nenhuma sintaxe, checker, ABI ou
  backend mudou. **LIMITAÇÕES**: `/sdcard/flow/output/flow` continua com modo
  `660` neste storage emulado. Próximo: continuar a FASE 7 ou passar ao corte
  seguinte do plano original do Flow.
- **Flow — FASE 7, primeira etapa: `Ctrl+R` como redo central (`2026-11-28`):**
  O README e a expectativa do Neovim diziam `u` para desfazer e `Ctrl+R` para
  refazer, mas `insert_key` tratava o byte `18` como `buffer_undo` e o PTY
  tinha fixado esse comportamento. `term.loi` agora nomeia `key_ctrl_r()`,
  `editor_key` encaminha o controle a `handle_control` antes de escolher o
  modo, e `handle_control` reusa `buffer_redo`; a interpretação antiga em
  insert foi removida. Failing-first: `tests/keyboard.sh` passou a digitar
  `Z`, sair com `Esc`, desfazer com `u`, refazer com `Ctrl+R` e salvar; com o
  binário anterior falhou `Ctrl+R nao refez o undo`, exit 1. O mesmo script
  também passou a exigir que `Ctrl+R` chegue em insert, normal, visual e
  command. Arquivos: `flow/src/term.loi`, `flow/src/input/keymap.loi`,
  `flow/tests/keyboard.sh`, `flow/README.md`, `development/DECISIONS.md`,
  `development/PROGRESS.md`. Verificação:
  `cd /root/loi/flow && LOI_BUILD_REBUILD=1 ../target/debug/loi make` →
  `[make] building flow (exe, debug)`, exit 0;
  `FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/keyboard.sh`,
  `sh tests/semantic.sh` e `sh tests/smoke.sh` → `flow: keyboard tests OK`,
  `flow: semantic tests OK`, `flow: smoke tests OK`;
  `EDITOR=/root/flow/output/flow ... sh tests/keyboard.sh` e
  `FLOW_EDITOR=/root/flow/output/flow ... sh tests/semantic.sh` → ambos OK
  com o binário copiado. Rust:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --all -- --check`
  sem saída, `cargo clippy --all-targets -- -D warnings` → `Finished dev
  profile`, `cargo test --all-targets` → **56 suítes, 809 passed, 0 failed,
  0 ignored**, exit 0
  (`/tmp/opencode/loi-cargo-test-fase7-ctrl-r-final.log`). A primeira
  tentativa desse gate foi interrompida por timeout do wrapper, sem código
  alterado; a reexecução está acima. `git diff --check` sem saída e
  `python3 tools/sync_examples.py --check` → `website/examples is in sync`.
  Fontes/tests/README e o binário final sincronizados em `/root/flow` e
  `/sdcard/flow`: `md5sum` dos três executáveis →
  `3b71b76e89c84373c38be8603d71cbfe`. **IMPLEMENTADO** para o redo por
  `Ctrl+R` em todos os modos; nenhuma sintaxe, checker, ABI ou backend mudou.
  **LIMITAÇÕES**: `/sdcard/flow/output/flow` continua com modo `660` neste
  storage emulado, embora os bytes sejam idênticos. Próximo: continuar a
  FASE 7 pelos demais keymaps/comandos pendentes, depois multibuffer/splits,
  cache/performance e testes/CI.
- **Flow — FASE 6: layout por componentes e janela de documentação (`2026-11-28`):**
  A tabline e a statusline viraram componentes próprios (`src/ui/tabline.loi` e
  `src/ui/statusline.loi`); `TABLINE_HEIGHT`, em `src/ui/layout.loi`, é a única
  constante de deslocamento vertical, reusada por render, `buffer_to_screen` e
  clique do mouse. A statusline passou a mostrar filetype, encoding, percentual
  do arquivo e contadores `E:` / `W:` além de modo, arquivo, posição e estado do
  LSP. O popup e a janela de documentação saíram de `src/ui/render.loi` para
  `src/ui/popup.loi`: a janela mostra até quatro linhas da `documentation` já
  trazida pelo compilador, acompanha `Ctrl+N` / `Ctrl+P`, fica abaixo do popup
  ou acima dele quando não cabe e nunca cobre a linha do cursor. Nenhuma
  sintaxe, resolvedor, checker, ABI ou backend mudou. Arquivos:
  `flow/src/ui/{layout,tabline,statusline,popup,render}.loi`, `flow/build.loi`,
  `flow/tests/{keyboard,semantic,smoke}.sh`, `flow/README.md`,
  `development/{PROGRESS,DECISIONS}.md`. Verificação:
  `cd /root/loi/flow && LOI_BUILD_REBUILD=1 ../target/debug/loi make` →
  `[make] building flow (exe, debug)`, exit 0;
  `FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/keyboard.sh`,
  `sh tests/semantic.sh` e `sh tests/smoke.sh` → `flow: keyboard tests OK`,
  `flow: semantic tests OK`, `flow: smoke tests OK`. `tests/semantic.sh` passou
  a conferir em PTY o texto `+ Documentation ` e a troca de documento ao
  selecionar o segundo item com `Ctrl+N`.
  `EDITOR=/root/flow/output/flow FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/keyboard.sh`
  e `FLOW_EDITOR=/root/flow/output/flow FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/semantic.sh`
  → ambos OK com o binário copiado. Rust:
  `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --all -- --check`
  sem saída, `cargo clippy --all-targets -- -D warnings` → `Finished dev
  profile`, e `cargo test --all-targets` → **56 suítes, 809 passed, 0 failed,
  0 ignored**, exit 0 (`/tmp/opencode/loi-cargo-test-fase6-final.log`);
  `git diff --check` sem saída e `python3 tools/sync_examples.py --check` →
  `website/examples is in sync`. Fontes/build/README/tests e o binário final
  foram sincronizados em `/root/flow` e `/sdcard/flow`: `md5sum` dos três
  executáveis → `1a3c1b981b9dd615608821c817c464f9`. **IMPLEMENTADO** para
  FASE 6, componentes de UI e janela de documentação. **LIMITAÇÕES**: a janela
  é omitida quando não há espaço sem cobrir a linha do cursor; permanecem as
  limitações da FASE 4 (reexports, range do hover, `active_argument` na linha
  atual e teto de 32 itens ricos), e `/sdcard/flow/output/flow` continua com
  modo `660` neste storage emulado, embora os bytes sejam idênticos. Próximas:
  FASES 7–10 originais do Flow (keymaps/comandos, multibuffer/splits,
  cache/performance e testes/CI).
- **Flow — FASE 5 original fechada: consolidação hover/doc/signatureHelp cross-module (`2026-11-28`):**
  A FASE 5 do plano original do Flow não exigiu código novo: a FASE 4 original
  já entregou os quatro kinds pelo compilador, e esta etapa apenas fechou a
  verificação em PTY real e a documentação. `flow/tests/semantic.sh` cobre o
  hover com `///` do módulo exportador (`K`), a assinatura com direção de
  parâmetro e tipo de retorno ao digitar `(`, o `gd` que abre
  `stdlib/std/convert.loi` na linha da declaração e o popup de `m::` que oferece
  só o export `open` (não a `flow secret`). `flow/README.md` descreve os quatro
  comportamentos e o uso do script. Verificação desta etapa:
  `cd /root/loi/flow && FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/semantic.sh`
  → `flow: semantic tests OK`;
  `EDITOR=/root/flow/output/flow FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/keyboard.sh`
  → `flow: keyboard tests OK`;
  `FLOW_EDITOR=/root/flow/output/flow FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/semantic.sh`
  → `flow: semantic tests OK`; `md5sum` dos executáveis em
  `/root/loi/flow/output/flow`, `/root/flow/output/flow` e
  `/sdcard/flow/output/flow` → `ac94335cbfc51c6e4b8bd3cf1c97849b` nos três;
  `git diff --check` sem saída e `python3 tools/sync_examples.py --check` →
  `website/examples is in sync`. **IMPLEMENTADO** e documentado; limitações
  remanescentes são as mesmas da FASE 4 (reexports, range do hover,
  `active_argument` na linha atual e teto de 32 itens ricos). Próximo: FASES
  6–10 do plano original do Flow (layout, keymaps/comandos,
  multibuffer/splits, cache/performance e testes/CI).
- **Flow — melhorias do parcial: coluna virtual, UTF-8 e cobertura PTY (`2026-11-28`):**
  `Buffer` e os `Snapshot`s de undo/redo passaram a registrar `cursor_preferred`;
  `buffer_sync_preferred` atualiza a coluna de tela em movimentos e edições
  horizontais, `buffer_apply_preferred` converte a preferência em byte ao
  subir/descer, e `buffer_byte_col_at_display` conta caracteres UTF-8 como uma
  coluna. `j`, `k`, `gg`/`G`, Page Up/Page Down e cliques preservam a coluna ao
  cruzar linhas curtas. `utf8_start_before`, `is_utf8_continuation` e
  `utf8_codepoint_len` fazem `buffer_backspace` e `buffer_delete_byte` removerem
  o código UTF-8 inteiro, mantendo um único `remember` por edição; `x`, `Delete`
  e Backspace deixam de gerar lead bytes órfãos. `Editor.last_search` guarda o
  termo de `/busca` e `n` repete a busca com o mesmo `buffer_find`;
  `move_to_match` unifica o posicionamento do cursor e a mensagem. `G` passou a
  ser tratado no keymap, e `gg`/`G` agora aceitam `count` com clamp no fim do
  arquivo. Arquivos:
  `flow/src/buffer.loi`, `flow/src/app/state.loi`, `flow/src/app/command.loi`,
  `flow/src/editor.loi`, `flow/src/input/keymap.loi`, `flow/tests/keyboard.sh`,
  `flow/README.md`, `development/DECISIONS.md`. `tests/keyboard.sh` agora cobre
  coluna virtual ASCII/UTF-8, backspace/delete de código UTF-8, `Ngg`/`NG`,
  `/` + `n`, Alt+tecla, mouse SGR 1006 e EOF do PTY. Verificação:
  `cd /root/loi/flow && LOI_BUILD_REBUILD=1 ../target/debug/loi make` →
  `[make] building flow (exe, debug)`, exit 0;
  `FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/keyboard.sh`,
  `sh tests/semantic.sh` e `sh tests/smoke.sh` → `flow: keyboard tests OK`,
  `flow: semantic tests OK`, `flow: smoke tests OK`;
  `EDITOR=/root/flow/output/flow` em `keyboard.sh` e
  `FLOW_EDITOR=/root/flow/output/flow` em `semantic.sh` → ambos OK;
  `cargo fmt --all -- --check` sem saída;
  `cargo clippy --all-targets -- -D warnings` → `Finished dev profile`, exit 0;
  `cargo test --all-targets` → **56 suítes, 809 passed, 0 failed, 0 ignored**,
  exit 0 (`/tmp/opencode/loi-cargo-test-cursor4.log`);
  `git diff --check` e `python3 tools/sync_examples.py --check` sem divergência.
  Fontes/tests/README e binário sincronizados em
  `/root/flow` e `/sdcard/flow`: `md5sum` dos três executáveis →
  `ac94335cbfc51c6e4b8bd3cf1c97849b` (cópia final feita após a última suíte;
  `smoke.sh` recompila com `LOI_BUILD_REBUILD=1` e o nome temporário do `.c`
  entra no binário, então hashes de rebuilds sucessivos podem diferir).
  **IMPLEMENTADO** para coluna virtual,
  UTF-8 em backspace/delete, `gg`/`G` com count, repetição de busca com `n` e
  testes PTY de Alt/mouse/EOF. **LIMITAÇÕES**: o storage emulado de
  `/sdcard/flow/output/flow` permanece não executável por modo `660`.
  Próximo: continuar pelas fases seguintes do plano original do Flow.
- **Flow — FASE 4 original, semântica do compilador no editor (`2026-11-28`):**
  `loi semantic-info` é uma superfície **aditiva** para `completion`, `hover`,
  `definition` e `signature`: reusa `resolve_import_with`, `ModuleView`,
  `ResolutionContext`, `load_module` e `build_resolution_context`, sem segundo
  resolvedor, lista hardcoded de módulos/funções ou mudança em `loi complete`,
  `loi lsp-info`, sintaxe, checker e ABI. `--buffer FILE` lê o texto não salvo
  do editor mantendo o documento original como âncora dos imports;
  `patch_incomplete_imports` e `load_module(..., tolerant: true)` preservam
  imports válidos enquanto o resto do buffer está incompleto. Completions
  qualificadas vêm de exports reais com `Visibility::Visible`, Rangos de
  `///`, direções de parâmetro, tipo de retorno e `activeParameter` alimentam
  hover/definition/signatureHelp. O Flow copia `documentation`, `insertText`,
  `filterText`, `sortText`, `source` e `signature` para `CompletionItem`, pede
  `textDocument/signatureHelp` ao digitar `(` ou `,`, mostra assinatura/parâmetro
  ativo no render e aceita `insertText`. Itens ricos do compilador vêm antes
  das palavras locais no popup; `::` com LSP conectado usa o compilador, e o
  fallback local continua apenas para modo offline/lexical. Um erro grave de
  inicialização de novos campos de `CompletionItem`/`SignatureHelp` (que
  travava o teclado) foi corrigido. Arquivos: `src/main.rs`, `src/imports.rs`,
  `examples/lsp_server.loi`, `stdlib/lsp/protocol.loi`, `tests/cli.rs`,
  `tests/lib_dir.rs`, `flow/src/lsp/{protocol,parse,client}.loi`,
  `flow/src/input/keymap.loi`, `flow/src/complete.loi`,
  `flow/src/ui/render.loi`, `flow/src/editor.loi`, `flow/tests/semantic.sh`,
  `flow/tests/smoke.sh`, `flow/README.md`, `README.md`, `SINTAXE.md`,
  `website/docs.html`, `website/examples/lsp_server.loi`, `AGENTS.md`,
  `DECISIONS.md`. Verificação: failing-first em `tests/cli.rs` para completion
  qualificada, imports, hover/definition/signature cross-module, visibilidade
  e `--buffer`; `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --all -- --check`
  sem saída; `cargo clippy --all-targets -- -D warnings` → `Finished dev profile`,
  exit 0; `cargo test --all-targets` → **56 suítes, 809 passed, 0 failed,
  0 ignored**, exit 0; `cd flow && LOI_BUILD_REBUILD=1 ../target/debug/loi make`
  → exit 0; `FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/keyboard.sh`,
  `sh tests/semantic.sh` e `sh tests/smoke.sh` → `flow: keyboard tests OK`,
  `flow: semantic tests OK`, `flow: smoke tests OK`; `EDITOR=/root/flow/output/flow`
  em `tests/keyboard.sh` e `FLOW_EDITOR=/root/flow/output/flow` em
  `tests/semantic.sh` → ambos OK; `python3 tools/sync_examples.py --check` →
  `website/examples is in sync`; `git diff --check` sem saída. Fontes/build/
  README/tests e binário sincronizados em `/root/flow` e `/sdcard/flow`:
  `md5sum` dos três executáveis → `82eeecec32b7a04659d6842a83654520`.
  **IMPLEMENTADO** para FASE 4 e para os testes PTY dedicados de hover com
  docs, `signatureHelp`, `gd` cross-module e visibilidade. **LIMITAÇÕES**:
  reexports ainda não viram completions do alias receptor, hover devolve range
  na posição do cursor (não no span inteiro), `active_argument` considera só a
  linha atual, o popup usa no máximo 32 itens ricos e `/sdcard/flow/output/flow`
  não é executável neste storage emulado (modo `660`, `execve` negado), embora
  os bytes sejam idênticos. A consolidação da FASE 5 está registrada no topo
  desta seção; depois vêm as FASES 6–10 do plano original.
- **Flow — FASE 4, keymaps centrais `Ctrl+C/S/V/W` (2026-11-28):** `term.loi` passou a nomear os códigos `3/19/22/23`, e `editor_key` encaminha essas quatro teclas a `handle_control` antes da seleção do modo, valendo em insert, normal, visual e command. `Ctrl+C`/`Ctrl+V` reaproveitam o registro de `yy`/`p`, `Ctrl+S` chama `save_editor` (a mesma implementação de `:w`) e `Ctrl+W` usa `buffer_delete_range` com `buffer_prev_word`, de modo que palavra e espaços anteriores formam uma única entrada de undo. Um erro de borrow encontrado durante a implementação foi corrigido capturando `column` antes da chamada mutável a `buffer_delete_range`. `tests/keyboard.sh` cobre as quatro teclas nos quatro modos e os comportamentos de copiar/colar, salvar sem sair e apagar a palavra anterior; `README.md` documenta as teclas. Nenhuma sintaxe, checker, ABI ou backend da linguagem mudou. Verificação: `cd /root/loi/flow && LOI_BUILD_REBUILD=1 ../target/debug/loi make` → `[make] building flow (exe, debug)`, exit 0; `FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/keyboard.sh` → `flow: keyboard tests OK`; `FLOW_LSP=/root/loi/target/debug/loi-lsp sh tests/smoke.sh` → `flow: keyboard tests OK` e `flow: smoke tests OK`; `export PATH=/root/.cargo/bin:$PATH RUSTFLAGS="-C linker=/usr/bin/gcc"; cargo fmt --check` sem saída, exit 0; `cargo clippy --all-targets -- -D warnings` → `Finished dev profile`, exit 0; `cargo test --all-targets` → **56 suítes, 804 passed, 0 failed, 0 ignored**. Fontes/build/README/tests e binário foram sincronizados em `/root/flow` e `/sdcard/flow`: `md5sum` dos três executáveis → `0b4cbdd6df26ab2d9513e01e710ea0a8`, e `sh /root/loi/flow/tests/keyboard.sh` com `EDITOR` apontando para o binário canônico e para `/root/flow/output/flow` → `flow: keyboard tests OK` em ambos. `/sdcard/flow/output/flow` contém os mesmos bytes, mas o armazenamento emulado mantém o modo `660` e ignora `chmod`; `execve` falha com `Permission denied`, então o teste PTY direto nesse caminho não é executável no ambiente. **IMPLEMENTADO** para as quatro teclas; **PENDENTE** para UTF-8 em backspace/delete, completion semântica sem listas hardcoded, `signatureHelp`, estabilidade do LSP, buffer/cursor, limites de renderização e ampliação dos testes PTY.
- **Flow — FASE 3, modularização sem mudança de comportamento (2026-11-28):** `editor.loi` (993 → 105 linhas) e `lsp.loi` (899 → 7 linhas) passaram a ser fachadas com `open import`. Estado/modos em `src/app/state.loi`, comandos `:`/busca/IO em `src/app/command.loi`, dispatch de teclas em `src/input/keymap.loi`, geometria/primitivas ANSI em `src/ui/layout.loi`, frame em `src/ui/render.loi`; o LSP foi dividido em `src/lsp/protocol.loi` (tipos + externs), `transport.loi` (frames/escape), `parse.loi` (respostas) e `client.loi` (ciclo de vida). `build.loi` passou a vigiar todos os novos arquivos; continua havendo apenas um `plan_source` (`src/main.loi`). Nenhuma semântica da linguagem, sintaxe, ABI ou backend foi alterado; completion/hover/diagnostics e todos os modos seguem com o mesmo comportamento observável. Verificação: `cd /root/loi/flow && LOI_BUILD_REBUILD=1 ../target/debug/loi make` → `[make] building flow (exe, debug)`, exit 0; `sh tests/keyboard.sh` → `flow: keyboard tests OK`; `sh tests/smoke.sh` → `flow: smoke tests OK` (inclui diagnósticos, completion e goto definition reais via `loi-lsp`). **IMPLEMENTADO**; próximas fases seguem pendentes (keymaps `Ctrl+C/S/V/W`, UTF-8 em backspace, completion semântica/signatureHelp, buffer/cursor e testes ampliados).
- **Flow — FASE 1/2, auditoria e entrada de teclado (2026-11-28):** a auditoria em `/tmp/opencode/flow-pty-audit.md` reproduziu em PTY real que setas/Home/End/Delete/Page Up/Page Down eram descartados em todos os modos (`term.loi:311` convertia todo negativo exceto mouse em `key_none`), que `Esc` isolado era engolido pelo libtermkey e que rajadas podiam perder bytes/mouse. `flow_shim.c` passou a decodificar para uma única fila de eventos (com fila auxiliar de posições de mouse e leitura em pedaços), `term::read_key` preserva explicitamente `-11..-19`/`-21`/`-2`, e `termkey_getkey_force` resolve `Esc` no timeout. `tests/keyboard.sh` cobre cada tecla especial em insert/normal/visual/command, Esc isolado, rajadas, UTF-8 e Ctrl+R; `tests/smoke.sh` agora também o executa. Verificação: `cd /root/loi/flow && LOI_BUILD_REBUILD=1 ../target/debug/loi make` → `[make] building flow (exe, debug)`, exit 0; `sh tests/keyboard.sh` → `flow: keyboard tests OK`; `sh tests/smoke.sh` → `flow: smoke tests OK`. **IMPLEMENTADO** para transporte de eventos e navegação com setas; **PENDENTE** para ações de `Ctrl+C/S/V/W`, UTF-8 em backspace e demais fases do plano (o relatório completo da FASE 1 está na conversa). Nenhuma sintaxe, checker, ABI ou backend da linguagem foi alterado.

## DECISIONS.md

| 2026-11-28 | FASE 6 do Flow separa tabline e statusline em `src/ui/tabline.loi` e `src/ui/statusline.loi`; `TABLINE_HEIGHT` em `ui/layout.loi` passa a ser a única constante do deslocamento vertical, usada por render, `buffer_to_screen` e clique do mouse. A statusline passa a mostrar filetype, encoding, percentual e contadores `E:`/`W:` além de modo, arquivo, posição e estado do LSP. | O pedido é uma interface com regiões independentes, não um popup maior. Componentes próprios evitam que o renderer concentre formatação e geometria; uma única constante impede que teclado, mouse e desenho discordem depois de resize. Os campos da statusline vêm do estado já existente (linhas do buffer e diagnósticos publicados), sem novo serviço, parsing textual ou mudança de sintaxe/ABI. | Implementado (testes PTY registrados em `PROGRESS.md`) |
| 2026-11-28 | A janela de documentação do Flow sai de `ui/popup.loi`: mostra no máximo quatro linhas de `documentation` do item selecionado, acompanha `Ctrl+N`/`Ctrl+P`, fica abaixo do popup ou acima dele quando não cabe e nunca cobre a linha do cursor. | A documentação já chega no `CompletionItem` do compilador; ler o buffer ou reconsultar a fonte apenas para desenhar a janela criaria uma segunda fonte de verdade. Derivar a posição da mesma `PopupLayout` usada pelo popup mantém teclado, mouse e desenho coerentes após resize; esconder a janela quando não há espaço preserva a edição. Nenhuma sintaxe, resolvedor, checker, ABI ou backend mudou. | Implementado (teste PTY registrado em `PROGRESS.md`) |
| 2026-11-28 | A FASE 5 original do Flow (consolidar hover/doc/`signatureHelp` cross-module) é fechada como etapa de verificação e documentação, sem código novo: os quatro kinds já vêm do compilador via `loi semantic-info`, e `flow/tests/semantic.sh` valida em PTY `K` com `///` do exportador, assinatura ao digitar `(`, `gd` no arquivo real do módulo e visibilidade no popup de alias. | Criar uma segunda implementação semântica só para “consolidar” geraria outra fonte de verdade e risco de divergência com o compilador. Uma fase de fechamento com teste PTY existente fixa o comportamento observável e deixa as limitações conhecidas explícitas antes de avançar para layout, keymaps, multibuffer e performance. | Implementado (validação PTY registrada em `PROGRESS.md`) |
| 2026-11-28 | Melhoria do parcial do Flow: `Buffer` e os `Snapshot`s de undo/redo passam a registrar `cursor_preferred`; `buffer_sync_preferred` o atualiza em movimentos e edições horizontais, `buffer_apply_preferred` converte a coluna de tela desejada em byte ao subir/descer, e `buffer_byte_col_at_display` conta caracteres UTF-8 como uma coluna. `j`, `k`, `gg`/`G`, Page Up/Page Down e movimentos do mouse deixam de perder a coluna ao cruzar linhas curtas. | A coluna em bytes do cursor não sobrevive a linhas mais curtas: o Neovim preserva a coluna de tela, e um editor para Loi precisa do mesmo comportamento em arquivos com strings UTF-8. Guardar a preferência em colunas de tela (e não em bytes) mantém a posição visual estável; restaurá-la no `Snapshot` evita que `u`/`Ctrl+R` abandonem a coluna. A conversão inversa é local ao buffer e reusa a mesma regra de largura já empregada no render, sem nova dependência ou mudança de ABI/sintaxe. | Implementado (testes PTY registrados em `PROGRESS.md`) |
| 2026-11-28 | Melhoria do parcial do Flow: `G` passou a existir no keymap normal, e `gg`/`G` aceitam o prefixo numérico (`3G`, `2gg`) com clamp no fim do arquivo; ambos preservam a coluna preferida. | O README e o PROGRESS anunciavam `gg`/`G`, mas apenas `gg` estava ligado e nenhum respeitava `count`. Reutilizar `take_count` e `buffer_apply_preferred` mantém uma única semântica de prefixo/coluna já usada por `j`/`k`, sem criar outro caminho de navegação. | Implementado (teste PTY registrado em `PROGRESS.md`) |
| 2026-11-28 | Melhoria do parcial do Flow: `Editor` guarda `last_search`, `execute_search` copia o termo antes de limpar a linha de comando, e `n` chama `repeat_search` a partir da posição atual. `move_to_match` passa a ser o único lugar que posiciona o cursor e escreve a mensagem do resultado. | A busca já funcionava, mas `n` estava documentado como não implementado; guardar o termo no estado evita reler a linha de comando (que é descartada no Enter) e reutilizar `buffer_find` mantém uma única semântica de busca. Fatorar `move_to_match` impede que `/` e `n` divirjam na conversão do código encontrado e na mensagem. Nenhuma tecla, sintaxe, checker ou ABI da linguagem mudou. | Implementado (teste PTY registrado em `PROGRESS.md`) |
| 2026-11-28 | Melhoria do parcial do Flow: `buffer_delete_byte` passa a apagar o código UTF-8 inteiro sob o cursor (lead byte + continuações), e `buffer_backspace` usa `utf8_start_before` para apagar o código anterior inteiro. O nome público é mantido para não quebrar os chamadores; `x`, `Delete` e Backspace deixam de corromper strings com `é`/`ç`. | Apagar um byte de continuação deixava um lead byte órfão e corrompia o arquivo em PTY real. A largura UTF-8 já era tratada no render e na coluna preferida; usar a mesma regra na deleção mantém uma única noção de código no buffer. Um único `remember` cobre a sequência inteira, preservando undo atômico sem nova dependência, sintaxe ou ABI. | Implementado (testes PTY registrados em `PROGRESS.md`) |
| 2026-11-28 | A FASE 4 original do Flow passa a responder completion, hover, definition e signatureHelp pelo compilador através de `loi semantic-info`, uma superfície **aditiva**: `loi complete`, `loi lsp-info`, a sintaxe, o checker e a ABI não mudam. O modo reusa `resolve_import_with`, `ModuleView`, `ResolutionContext`, `load_module` e `build_resolution_context`; `--buffer FILE` lê o texto não salvo mantendo o caminho original do documento como âncora dos imports. Buffers incompletos preservam imports válidos, apenas `Visibility::Visible` é oferecido, e os demais kinds caem em `lsp-info`. O popup prioriza os itens ricos do compilador e mantém as palavras locais como fallback. | O editor não pode ser a fonte de verdade da semântica: listas hardcoded de módulos/funções e parsing textual próprio divergiriam do compilador e poderiam expor flows `sealed`. Um segundo resolvedor de imports seria mais uma implementação a manter; reutilizar o resolvedor real com um modo tolerante a código inacabado permite responder enquanto o usuário digita. Ancorar imports no documento original evita perder caminhos relativos quando o conteúdo vem do buffer; manter os comandos antigos intactos preserva compatibilidade com editores e testes existentes. | Implementado (validação completa registrada em `PROGRESS.md`) |
| 2026-11-28 | Flow splits `editor.loi` and `lsp.loi` into organizational modules behind `open import` facades | The compiler merges all imported modules into one translation unit, so the split is about ownership, not separate compilation. State, commands, keymaps, layout/render and LSP protocol/transport/parse/client now have one responsibility each; `plan_watch` covers every file while `plan_source` stays `src/main.loi` to preserve generic monomorphizations. Public names (`editor::Editor`, `editor::editor_key`, `lsp::LspClient`, `lsp::lsp_*`) remain unchanged through re-export, and every PTY smoke/keyboard/LSP test stayed green. | Active; Flow FASE 3 |
| 2026-11-28 | Flow FASE 4 gives `Ctrl+C`, `Ctrl+S`, `Ctrl+V` and `Ctrl+W` one central dispatch in `handle_control`/`editor_key`, valid in insert, normal, visual and command mode. `Ctrl+C`/`Ctrl+V` reuse the `yy`/`p` line register, `Ctrl+S` calls `save_editor` (the same flow used by `:w`) and `Ctrl+W` uses `buffer_delete_range` so the word plus its preceding spaces is one undo entry. | A PTY audit found that Ctrl+C/S/V/W never reached `handle_control`; adding per-mode handlers would multiply the same behaviour in four places and let modes drift. Keeping the decisions in the key dispatcher preserves the single event contract and makes the four controls observable everywhere. Reusing existing yank/paste/save flows avoids a second source of truth for editing and file IO; a range delete keeps Ctrl+W atomic in the undo stack instead of simulating repeated backspaces. Numeric codes live only in `term.loi` (`3/19/22/23`); no language syntax, checker or ABI changed. | Active; Flow FASE 4 |
| 2026-11-28 | Flow decodes all terminal input into a single integer event queue in the C shim; `term.loi` is the only layer that knows the numeric contract | A PTY audit showed that special keys (`-11..-19`) were discarded by `read_key`, a lone `Esc` never left libtermkey, and rapid bursts could drop bytes or mouse positions. One queue preserves every decoded event in order without leaking libtermkey internals into the editor, and a parallel mouse-position queue keeps the `-21` payload aligned; `termkey_getkey_force` resolves a partial Escape after the existing 16 ms timeout. The numeric ABI stays compatible with `handle_control`, so this phase does not change keymaps, syntax or the checker. | Active; Flow FASE 2 |
