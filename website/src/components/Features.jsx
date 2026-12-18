import React from "react";

const features = [
  {
    title: "Arrows, not guesswork",
    body: (
      <>
        Every parameter declares <code>&lt;-</code>, <code>-&gt;</code> or <code>&lt;-&gt;</code>.
        Calls mark writes, so a reader can see which arguments will change.
      </>
    ),
    icon: (
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
        <path d="M4 12h13" />
        <path d="m13 6 6 6-6 6" />
        <path d="M4 6v12" />
      </svg>
    ),
  },
  {
    title: "Ownership without lifetimes",
    body: (
      <>
        One live name per value. Transfer with <code>give(x)</code>, duplicate explicitly with{" "}
        <code>clone(x)</code>. No garbage collector and no borrow checker.
      </>
    ),
    icon: (
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
        <path d="M7 7h10v10H7z" />
        <path d="M4 12h3M17 12h3M12 4v3M12 17v3" />
      </svg>
    ),
  },
  {
    title: "Regions, not leaks",
    body: (
      <>
        <code>protect {"{ }"}</code> owns every allocation inside it. When the block ends, its memory dies
        as a region — no per-value destructors, no defer.
      </>
    ),
    icon: (
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
        <path d="M4 7h16v10H4z" />
        <path d="M8 7V4h8v3M8 17v3h8v-3" />
      </svg>
    ),
  },
  {
    title: "Shapes are data",
    body: (
      <>
        <code>shape Vec2 {"{ x: f64, y: f64 }"}</code> declares a named record with defaults and no methods.
        Literals use brackets: <code>Vec2 {"{ x: 1, y: 2 }"}</code>.
      </>
    ),
    icon: (
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
        <path d="M5 5h14v14H5z" />
        <path d="M9 9h6M9 13h6M9 17h3" />
      </svg>
    ),
  },
  {
    title: "A small, closed core",
    body: (
      <>
        A fixed intrinsic set covers I/O, math and <code>len</code>. Everything else grows in{" "}
        <code>stdlib/std.loi</code>, written in Loi itself.
      </>
    ),
    icon: (
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
        <path d="M4 19V5M4 19h16" />
        <path d="m7 15 4-5 3 3 5-7" />
      </svg>
    ),
  },
  {
    title: "A real, inspectable compiler",
    body: (
      <>
        Lex, parse, format, check, emit C, build and run. The pipeline is deliberately small enough to
        read, test and extend.
      </>
    ),
    icon: (
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
        <path d="m8 9-4 3 4 3M16 9l4 3-4 3M14 5l-4 14" />
      </svg>
    ),
  },
];

export default function Features() {
  return (
    <section className="section" aria-labelledby="why-loi">
      <div className="container">
        <div className="section-head reveal">
          <p className="section-kicker">Why Loi</p>
          <h2 id="why-loi">The language tells you where the data goes.</h2>
          <p className="section-sub">
            Loi removes the hidden parts of systems programming: implicit copies, borrowed-forever values
            and cleanup you have to remember. The shape of a declaration is the shape of its data flow.
          </p>
        </div>
        <div className="feature-grid">
          {features.map((f) => (
            <article className="feature-card reveal" key={f.title}>
              <div className="feature-icon" aria-hidden="true">
                {f.icon}
              </div>
              <h3>{f.title}</h3>
              <p>{f.body}</p>
            </article>
          ))}
        </div>
      </div>
    </section>
  );
}
