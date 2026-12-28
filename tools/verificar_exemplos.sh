#!/usr/bin/env bash
# Compila todos os exemplos nos backends C e LLVM e mostra o resultado.
# Uso: bash tools/verificar_exemplos.sh [saida.txt]
set -u

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root" || exit 1

loi="target/debug/loi"
if [ ! -x "$loi" ]; then
    cargo build || exit 1
fi

out="${1:-target/exemplos-resultado.txt}"
mkdir -p target
mkdir -p target/exemplos-out

: > "$out"
for backend in c llvm; do
    echo "=== backend $backend ===" >> "$out"
    for f in examples/*.loi; do
        name="$(basename "$f" .loi)"
        if [ "$backend" = "c" ]; then
            flag=""
        else
            flag="--backend llvm"
        fi
        if $loi build "$f" $flag -o "target/exemplos-out/${name}_${backend}" 2>target/exemplos-err.txt; then
            echo "PASS  $f" >> "$out"
        else
            echo "FAIL  $f  :: $(head -1 target/exemplos-err.txt)" >> "$out"
        fi
    done
done

echo "resultado em $out"
grep -c '^PASS' "$out"
grep -c '^FAIL' "$out"
