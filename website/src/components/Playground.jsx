import React from "react";

export default function Playground() {
  return (
    <section className="section" aria-labelledby="playground">
      <div className="container">
        <div className="section-head reveal">
          <p className="section-kicker">Playground</p>
          <h2 id="playground">Do código à janela, sem mudar de ferramenta.</h2>
          <p className="section-sub">
            O mesmo botão Run compila programas de console, abre renderização raylib e toca áudio.
            Enquanto você edita, o servidor LSP escrito em Loi publica diagnósticos reais.
          </p>
        </div>

        <div className="steps">
          <article className="step">
            <span className="n">01</span>
            <h3>Escreva</h3>
            <p>Escolha um exemplo ou comece do zero. O editor usa a sintaxe canônica Flow Syntax.</p>
            <code>loi check main.loi</code>
          </article>
          <article className="step">
            <span className="n">02</span>
            <h3>Execute</h3>
            <p>O servidor detecta o alvo: binário nativo no console ou WebAssembly no canvas.</p>
            <code>loi build main.loi</code>
          </article>
          <article className="step">
            <span className="n">03</span>
            <h3>Diagnostique</h3>
            <p>
              O LSP em Loi roda <code>loi check</code>, envia erros e avisos para o painel Problems e
              sugere nomes enquanto você digita.
            </p>
            <code>textDocument/publishDiagnostics · textDocument/completion</code>
          </article>
        </div>

        <div className="cmp-wrap">
          <table className="cmp">
            <thead>
              <tr>
                <th>Programa</th>
                <th>No playground</th>
                <th>Alvo</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <td>Console / lib</td>
                <td>Stdout no painel Console</td>
                <td>C11 nativo</td>
              </tr>
              <tr>
                <td>raylib / áudio</td>
                <td>Janela WebAssembly na aba Preview</td>
                <td>Emscripten + WebGL/WebAudio</td>
              </tr>
              <tr>
                <td>Qualquer edição</td>
                <td>Diagnósticos em Problems</td>
                <td>LSP sobre stdio</td>
              </tr>
            </tbody>
          </table>
        </div>
        <p className="fine">Sem emcc instalado, os exemplos WebAssembly pré-compilados são usados automaticamente.</p>

        <div className="gallery">
          <a className="g-card" href="playground.html">
            <b>Bolas com raylib</b>
            <span>Clique para criar, setas para trocar a cor.</span>
            <code>raylib_web.loi</code>
          </a>
          <a className="g-card" href="playground.html">
            <b>Síntese de som</b>
            <span>Waveforms gerados por matemática em Loi.</span>
            <code>sound_synth.loi</code>
          </a>
          <a className="g-card" href="playground.html">
            <b>Visualizador de áudio</b>
            <span>Sequenciador inspirado no C3.</span>
            <code>audio_visualizer.loi</code>
          </a>
          <a className="g-card" href="docs.html#stdlib">
            <b>LSP em Loi</b>
            <span>JSON-RPC, diagnósticos e spawn de processos.</span>
            <code>lsp_server.loi</code>
          </a>
        </div>
      </div>
    </section>
  );
}
