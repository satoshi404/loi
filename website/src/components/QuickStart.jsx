import React, { useState } from "react";

export default function QuickStart() {
  const [tab, setTab] = useState("build");
  return (
    <section className="section" aria-labelledby="quick-start">
      <div className="container">
        <div className="section-head reveal">
          <p className="section-kicker">Quick start</p>
          <h2 id="quick-start">From source to executable in three commands.</h2>
        </div>

        <div className="split">
          <div className="install-block reveal">
            <div className="install-tabs" role="tablist" aria-label="Quick start modes">
              <button
                className={`install-tab ${tab === "build" ? "is-active" : ""}`}
                type="button"
                data-tab="build"
                role="tab"
                onClick={() => setTab("build")}
              >
                Build
              </button>
              <button
                className={`install-tab ${tab === "run" ? "is-active" : ""}`}
                type="button"
                data-tab="run"
                role="tab"
                onClick={() => setTab("run")}
              >
                Run an example
              </button>
              <button
                className={`install-tab ${tab === "play" ? "is-active" : ""}`}
                type="button"
                data-tab="play"
                role="tab"
                onClick={() => setTab("play")}
              >
                Playground
              </button>
            </div>
            {tab === "build" && (
              <div className="install-panel is-active" data-panel="build" role="tabpanel">
                <pre>
                  <span className="prompt">$</span> cargo build
                  {"\n"}
                  <span className="prompt">$</span> ./target/debug/loi --version
                </pre>
              </div>
            )}
            {tab === "run" && (
              <div className="install-panel is-active" data-panel="run" role="tabpanel">
                <pre>
                  <span className="prompt">$</span> ./target/debug/loi check examples/tictactoe.loi
                  {"\n"}
                  <span className="prompt">$</span> ./target/debug/loi build examples/tictactoe.loi -o tictactoe
                  {"\n"}
                  <span className="prompt">$</span> ./tictactoe
                </pre>
              </div>
            )}
            {tab === "play" && (
              <div className="install-panel is-active" data-panel="play" role="tabpanel">
                <pre>
                  <span className="prompt">$</span> cargo build
                  {"\n"}
                  <span className="prompt">$</span> node website/server.mjs
                  {"\n"}
                  <span className="prompt">#</span> open http://localhost:4173/playground.html
                </pre>
              </div>
            )}
          </div>

          <div className="split-head reveal">
            <p className="section-kicker">No hidden runtime</p>
            <h2>Compile it, read the C, run the binary.</h2>
            <p>
              LLVM is the preferred backend for new programs. C11 remains the default backend, semantic
              reference and compatibility path: it emits one translation unit and invokes the system C
              compiler. There is no VM, no package manager dependency and no runtime framework.
            </p>
            <ul className="check-list">
              <li>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                  <path d="m5 12 4 4L19 6" />
                </svg>
                <span>
                  <code>loi gen</code> writes the generated C you can inspect.
                </span>
              </li>
              <li>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                  <path d="m5 12 4 4L19 6" />
                </svg>
                <span>
                  <code>loi build --emit exe|obj|lib</code> produces executables, objects or archives.
                </span>
              </li>
              <li>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                  <path d="m5 12 4 4L19 6" />
                </svg>
                <span>
                  <code>loi fmt</code> is the canonical formatter for the only accepted syntax.
                </span>
              </li>
            </ul>
            <div className="hero-actions">
              <a className="btn" href="docs.html#cli">
                CLI reference
              </a>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
