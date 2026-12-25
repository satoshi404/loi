import React from "react";

const items = [
  { title: "Variadic flows", body: "flow count(... xs: i32) => u64 { => len(xs) } — trailing arguments collected into a slice. Works in C11 and LLVM." },
  { title: "LLVM multi-file builds", body: "loi build --backend llvm a.loi b.loi -o prog — compiles each file to an object and links them. Use --obj-dir for incremental builds." },
  { title: "Color diagnostics", body: "Compiler output now uses ANSI colors on Windows (via ENABLE_VIRTUAL_TERMINAL_PROCESSING), respecting NO_COLOR and CLICOLOR_FORCE." },
  { title: "std::color", body: "New module stdlib/std/color.loi with paint, rgb, named colors and styles — all pure Loi." },
  { title: "Help per command", body: "loi --help build and loi help build show concise per-command and per-option help. Unknown topics exit with code 2." },
  { title: "Slice capacity trap", body: "xs.len = n now traps when n > capacity with identical message in both backends. .cap is internal." },
];

export default function Recent() {
  return (
    <section className="section" aria-labelledby="recent-features">
      <div className="container">
        <div className="section-head reveal">
          <p className="section-kicker">New in v2.1.0</p>
          <h2 id="recent-features">Recent additions</h2>
          <p className="section-sub">
            The compiler now supports user-declared variadic flows in both backends, multi-file LLVM
            builds, and improved diagnostics.
          </p>
        </div>
        <div className="feature-grid">
          {items.map((it) => (
            <article className="feature-card reveal" key={it.title}>
              <div className="feature-icon" aria-hidden="true">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
                  <path d="M8 4h12l4 4v12H4V4z" />
                </svg>
              </div>
              <h3>{it.title}</h3>
              <p>{it.body}</p>
            </article>
          ))}
        </div>
      </div>
    </section>
  );
}
