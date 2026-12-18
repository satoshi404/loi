import React from "react";
import { highlight } from "../lib/highlight.js";

const code = `// A flow declares its data flow up front.
open flow normalize
    <- value: f64        // read-only view
    -> out: f64          // caller's variable is initialized
    <-> total: f64       // read and write
    => f64               // single result
{
    total += value
    out = value / total
    => out
}

open flow main
    => i32
{
    mut sum: f64 <- 0
    mut ratio: f64

    normalize(10, -> ratio, <-> sum)
    print("normalized\\n")
    => 0
}`;

export default function FlowSyntax() {
  const copy = () => navigator.clipboard?.writeText(code);
  return (
    <section className="section" aria-labelledby="flow-syntax">
      <div className="container split">
        <div className="split-head reveal">
          <p className="section-kicker">The Flow Syntax</p>
          <h2 id="flow-syntax">Read the direction of every value.</h2>
          <p>
            Loi's surface is built from three ideas: braces delimit scopes, brackets delimit data, and
            arrows show movement. The same glyphs appear in declarations, calls and loops.
          </p>
          <ul className="check-list">
            <li>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <path d="m5 12 4 4L19 6" />
              </svg>
              <span>
                <code>&lt;-</code> reads, <code>-&gt;</code> initializes, <code>&lt;-&gt;</code> reads and writes.
              </span>
            </li>
            <li>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <path d="m5 12 4 4L19 6" />
              </svg>
              <span>
                <code>x &lt;- v</code> binds immutably; <code>mut x &lt;- v</code> allows assignment.
              </span>
            </li>
            <li>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <path d="m5 12 4 4L19 6" />
              </svg>
              <span>
                <code>=&gt; value</code> is the result flowing out; there is no <code>return</code> keyword.
              </span>
            </li>
            <li>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <path d="m5 12 4 4L19 6" />
              </svg>
              <span>
                <code>open</code> exports; <code>sealed</code> is the default.
              </span>
            </li>
          </ul>
          <div className="hero-actions">
            <a className="btn" href="docs.html#language">
              Language tour
            </a>
          </div>
        </div>

        <div className="code-window reveal">
          <div className="code-window-bar">
            <span className="code-dots" aria-hidden="true">
              <i></i>
              <i></i>
              <i></i>
            </span>
            <span className="code-filename">directions.loi</span>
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
