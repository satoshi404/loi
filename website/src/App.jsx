import React, { useEffect } from "react";
import Header from "./components/Header.jsx";
import Hero from "./components/Hero.jsx";
import Stats from "./components/Stats.jsx";
import Features from "./components/Features.jsx";
import FlowSyntax from "./components/FlowSyntax.jsx";
import Recent from "./components/Recent.jsx";
import QuickStart from "./components/QuickStart.jsx";
import Playground from "./components/Playground.jsx";
import Explore from "./components/Explore.jsx";
import Footer from "./components/Footer.jsx";

export default function App() {
  useEffect(() => {
    const header = document.querySelector(".site-header");
    const onScroll = () => {
      if (header) header.classList.toggle("is-scrolled", window.scrollY > 8);
    };
    onScroll();
    window.addEventListener("scroll", onScroll, { passive: true });
    if ("IntersectionObserver" in window) {
      const observer = new IntersectionObserver(
        (entries) => {
          entries.forEach((entry) => {
            if (entry.isIntersecting) entry.target.classList.add("is-visible");
          });
        },
        { threshold: 0.08 }
      );
      document.querySelectorAll(".reveal").forEach((el) => observer.observe(el));
      return () => {
        window.removeEventListener("scroll", onScroll);
        observer.disconnect();
      };
    }
    document.querySelectorAll(".reveal").forEach((el) => el.classList.add("is-visible"));
    return () => window.removeEventListener("scroll", onScroll);
  }, []);
  return (
    <>
      <a className="skip-link" href="#main">Skip to content</a>
      <Header />
      <main id="main">
        <Hero />
        <Stats />
        <Features />
        <FlowSyntax />
        <Recent />
        <QuickStart />
        <Playground />
        <Explore />
        <section className="section-tight" aria-labelledby="status">
          <div className="container">
            <div className="callout reveal">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <circle cx="12" cy="12" r="9" />
                <path d="M12 8h.01M11 12h1v4h1" />
              </svg>
              <div>
                <strong>Flow Syntax cleanup is complete.</strong> Legacy keywords such as <code>fun</code>,
                <code>interface</code>, <code>let</code>, <code>move</code> and <code>copy</code> are no
                longer accepted. Every example and test uses canonical Loi.
              </div>
            </div>
          </div>
        </section>
      </main>
      <Footer />
    </>
  );
}
