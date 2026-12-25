import React from "react";

const stats = [
  { value: "4", label: "flow directions" },
  { value: "0", label: "legacy syntax forms" },
  { value: "1", label: "owner per value" },
  { value: "LLVM", label: "preferred backend" },
  { value: "900+", label: "tests passing" },
];

export default function Stats() {
  return (
    <section className="section-tight" aria-labelledby="stats-title">
      <div className="container">
        <h2 id="stats-title" className="visually-hidden">
          Key statistics
        </h2>
        <div className="stats reveal">
          {stats.map((s) => (
            <div className="stat" key={s.label}>
              <div className="stat-value">{s.value}</div>
              <div className="stat-label">{s.label}</div>
            </div>
          ))}
        </div>
      </div>
    </section>
  );
}
