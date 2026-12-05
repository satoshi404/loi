#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --quiet
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
./target/debug/loi build benchmarks/fib.loi --release -o "$work/fib_loi"
cc -O2 -std=c11 benchmarks/fib.c -o "$work/fib_c"
python3 - "$work/fib_loi" "$work/fib_c" <<'PY'
import subprocess, sys, time
for name, path in [("Loi", sys.argv[1]), ("C", sys.argv[2])]:
    start = time.perf_counter()
    result = subprocess.run([path])
    elapsed = time.perf_counter() - start
    print(f"{name}: {elapsed:.4f}s (exit {result.returncode})")
PY
