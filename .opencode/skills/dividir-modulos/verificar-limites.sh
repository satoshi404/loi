#!/usr/bin/env bash
# Lista arquivos > 800 linhas e funções > 100 linhas em src/.
set -u

root="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$root" || exit 1

status=0

echo "== arquivos com mais de 800 linhas =="
while IFS= read -r line; do
    lines="${line%% *}"
    file="${line#* }"
    if [ "$lines" -gt 800 ]; then
        echo "$lines  $file"
        status=1
    fi
done < <(find src -name '*.rs' -print0 | xargs -0 wc -l | awk '$2 != "total" {print $1" "$2}' | sort -rn)

echo "== funcoes com mais de 100 linhas =="
python3 - << 'PY' || status=1
import glob, re, sys

bad = False
for path in sorted(glob.glob('src/**/*.rs', recursive=True)):
    lines = open(path, encoding='utf-8').read().splitlines()
    i = 0
    while i < len(lines):
        if re.search(r'\bfn\s+\w+', lines[i]):
            k = i
            while k < len(lines) and '{' not in lines[k]:
                k += 1
            if k < len(lines):
                depth = 0
                end = None
                for idx in range(k, len(lines)):
                    for ch in lines[idx]:
                        if ch == '{':
                            depth += 1
                        elif ch == '}':
                            depth -= 1
                    if depth == 0 and idx >= k:
                        end = idx
                        break
                if end is not None:
                    span = end - i + 1
                    if span > 100:
                        name = re.search(r'\bfn\s+(\w+)', lines[i])
                        label = name.group(1) if name else '?'
                        print(f"{path}:{i+1}  {span} linhas  fn {label}")
                        bad = True
                    i = end
        i += 1
sys.exit(1 if bad else 0)
PY

if [ "$status" -ne 0 ]; then
    echo "FALHA: limites de 800 linhas por arquivo ou 100 linhas por funcao ultrapassados."
    exit 1
fi
echo "OK: limites respeitados."
exit 0
