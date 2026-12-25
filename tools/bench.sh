#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --quiet
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for loi in benchmark/*.loi; do
    name=$(basename "$loi" .loi)
    echo "=== $name ==="
    ./target/debug/loi build "$loi" --release -o "$work/${name}_loi"
    if [ -f "benchmark/${name}_ref.c" ]; then
        cc -O2 -std=c11 "benchmark/${name}_ref.c" -o "$work/${name}_c"
    fi
    python3 - "$work/${name}_loi" "$work/${name}_c" "$name" <<'PY'
import subprocess, sys, time, os
name = sys.argv[3]
for label, path in [("Loi", sys.argv[1]), ("C", sys.argv[2])]:
    if not os.path.exists(path):
        continue
    start = time.perf_counter()
    result = subprocess.run([path])
    elapsed = time.perf_counter() - start
    print(f"{label}: {elapsed:.4f}s (exit {result.returncode})")
PY
done
