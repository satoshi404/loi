import React from "react";

const cards = [
  { href: "docs.html#getting-started", title: "Getting started", body: "Build the compiler, run your first flow, and learn the project layout." },
  { href: "docs.html#language", title: "Language tour", body: "Shapes, flows, directions, bindings, control flow and slice literals." },
  { href: "docs.html#ownership", title: "Ownership & memory", body: "give, clone, protect and the region model." },
  { href: "docs.html#stdlib", title: "Standard library", body: "The closed intrinsic set and the explicitly imported stdlib/std.loi." },
  { href: "docs.html#examples", title: "Examples", body: "Tic-tac-toe, particles, geometry, iteration and the standard library." },
  { href: "playground.html", title: "Playground", body: "Compile, execute e diagnostique Loi no navegador, incluindo raylib e áudio." },
];

export default function Explore() {
  return (
    <section className="section" aria-labelledby="explore">
      <div className="container">
        <div className="section-head reveal">
          <p className="section-kicker">Explore</p>
          <h2 id="explore">Documentation, examples and a real playground.</h2>
          <p className="section-sub">
            The playground compiles and runs code with the actual Loi compiler on a local Node server.
            The documentation covers the complete canonical language.
          </p>
        </div>
        <div className="feature-grid">
          {cards.map((c) => (
            <a className="feature-card reveal" href={c.href} key={c.title}>
              <div className="feature-icon" aria-hidden="true">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
                  <path d="M5 4h11l3 3v13H5z" />
                </svg>
              </div>
              <h3>{c.title}</h3>
              <p>{c.body}</p>
            </a>
          ))}
        </div>
      </div>
    </section>
  );
}
