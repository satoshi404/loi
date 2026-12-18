import React from "react";
import { highlight } from "../lib/highlight.js";

const code = `shape Vec2 { x: f64, y: f64 }

shape Particle {
    pos:   Vec2
    vel:   Vec2
    alive: bool = true
}

open flow step
    <-> p: Particle
    <- dt: f64
{
    p.pos.x += p.vel.x * dt
    p.pos.y += p.vel.y * dt

    if p.pos.y < 0 {
        p.alive = false
    }
}

open flow main
    => i32
{
    mut p: Particle <- Particle {
        pos: Vec2 { x: 0, y: 10 },
        vel: Vec2 { x: 2, y: -1 },
    }

    step(<-> p, 1.0)
    print("particle updated\\n")
    => 0
}`;

export default function Hero() {
  const copy = () => navigator.clipboard?.writeText(code);
  return (
    <section className="hero" aria-labelledby="hero-title">
      <div className="container hero-grid">
        <div>
          <span className="eyebrow" aria-hidden="true">
            <span className="dot"></span> Loi Flow Syntax · canonical
          </span>
          <h1 id="hero-title">
            Program like <span className="gradient-text">data flows.</span>
          </h1>
          <p className="hero-lead">
            Loi is a compiled systems language where every signature states what comes in
            and what goes out. <strong>Brackets are data, braces are scopes, arrows are movement.</strong>
            One owner, no lifetimes, no borrow checker.
          </p>
          <div className="hero-actions">
            <a className="btn btn-primary" href="docs.html#getting-started">Get started</a>
            <a className="btn" href="playground.html">
              Open playground <span aria-hidden="true">→</span>
            </a>
          </div>
          <div className="hero-meta">
            <span>
              <i aria-hidden="true"></i> C11 &amp; LLVM backends
            </span>
            <span>
              <i aria-hidden="true"></i> 900+ automated tests
            </span>
            <span>
              <i aria-hidden="true"></i> LSP + WebAssembly playground
            </span>
            <span>
              <i aria-hidden="true"></i> Multi-file builds
            </span>
          </div>
        </div>

        <div className="code-window reveal">
          <div className="code-window-bar">
            <span className="code-dots" aria-hidden="true">
              <i></i>
              <i></i>
              <i></i>
            </span>
            <span className="code-filename">particle.loi</span>
            <button className="code-copy" type="button" onClick={copy} aria-label="Copy code">
              copy
            </button>
          </div>
          <pre>
            <code className="language-loi" data-loi dangerouslySetInnerHTML={{ __html: highlight(code) }} />
          </pre>
        </div>
      </div>
    </section>
  );
}
