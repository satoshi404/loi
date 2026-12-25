import React, { useState } from "react";

export default function Header() {
  const [open, setOpen] = useState(false);
  return (
    <header className="site-header">
      <div className="container nav">
        <a className="brand" href="index.html" aria-label="Loi home">
          <span className="brand-mark" aria-hidden="true">
            <img src="/assets/logo.svg" alt="" width="20" height="20" />
          </span>
          <span>Loi</span>
          <span className="brand-badge">v2.1.0</span>
        </a>
        <nav className={`nav-links ${open ? "is-open" : ""}`} aria-label="Primary navigation">
          <a href="docs.html">Documentation</a>
          <a href="docs.html#language">Language</a>
          <a href="docs.html#ownership">Ownership</a>
          <a href="docs.html#stdlib">Standard library</a>
          <a href="playground.html">Playground</a>
        </nav>
        <div className="nav-actions">
          <a className="btn btn-primary btn-small" href="playground.html">Try Loi</a>
          <button
            className="nav-toggle"
            type="button"
            aria-label="Toggle navigation"
            aria-expanded={open}
            aria-controls="nav-links"
            onClick={() => setOpen((v) => !v)}
          >
            <span></span>
          </button>
        </div>
      </div>
    </header>
  );
}
