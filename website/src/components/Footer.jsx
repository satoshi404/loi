import React from "react";

export default function Footer() {
  return (
    <footer className="site-footer">
      <div className="container">
        <div className="footer-grid">
          <div className="footer-brand">
            <a className="brand" href="index.html">
              <span className="brand-mark" aria-hidden="true">
                <img src="/assets/logo.svg" alt="" width="20" height="20" />
              </span>
              <span>Loi</span>
            </a>
            <p>A compiled systems language built around explicit flow, single ownership and lexical memory regions.</p>
          </div>
          <div className="footer-col">
            <h4>Learn</h4>
            <a href="docs.html#getting-started">Getting started</a>
            <a href="docs.html#language">Language tour</a>
            <a href="docs.html#ownership">Ownership</a>
            <a href="docs.html#stdlib">Standard library</a>
          </div>
          <div className="footer-col">
            <h4>Tools</h4>
            <a href="playground.html">Playground</a>
            <a href="docs.html#cli">CLI reference</a>
            <a href="docs.html#examples">Examples</a>
            <a href="docs.html#reference">Reference</a>
          </div>
          <div className="footer-col">
            <h4>Project</h4>
            <a href="docs.html#status">Status</a>
            <a href="docs.html#design">Design decisions</a>
            <a href="docs.html#roadmap">Roadmap</a>
            <a href="docs.html#contribute">Contributing</a>
          </div>
        </div>
        <div className="footer-bottom">
          <span>
            <i aria-hidden="true"></i> Loi 2.1.0 · Flow Syntax
          </span>
          <span>MIT OR Apache-2.0 · built with Rust and C11</span>
        </div>
      </div>
    </footer>
  );
}
