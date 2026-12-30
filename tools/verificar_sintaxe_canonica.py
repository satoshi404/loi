#!/usr/bin/env python3
"""Verifica formas antigas de sintaxe em blocos `loi` de .md e em arquivos .loi.

Varre os .md do projeto (exceto vendor/) e os .loi de examples/, stdlib/,
website/examples/ e tests/abi/. Ignora comentarios e strings antes de procurar:

- `[]T` (slice escrita como []T);
- palavras que nao sao mais sintaxe: interface, enum, union, fun, let, var,
  visible, hidden, inout, return;
- `out x` como declaracao antiga de direcao;
- `move(...)`/`copy(...)` ou `move x`/`copy x` como palavras-chave antigas.

Uso: python3 tools/verificar_sintaxe_canonica.py
"""

import glob
import os
import re
import sys

ROOT_MD_SKIP = ("vendor/", "target/", ".git/")
LOI_DIRS = ("examples/", "stdlib/", "website/examples/", "tests/abi/")

PATTERNS = [
    ("[]T", re.compile(r"\[\]\s*[A-Za-z_]")),
    (
        "palavra antiga",
        re.compile(r"\b(interface|enum|union|fun|let|var|visible|hidden|inout|return)\b"),
    ),
    ("direcao antiga", re.compile(r"\bout\s+[A-Za-z_]")),
    ("palavra antiga", re.compile(r"\b(move|copy)\s*\(|\b(move|copy)\s+[A-Za-z_]")),
]


def strip_code(text):
    """Remove comentarios // e strings, mantendo as quebras de linha."""
    out = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == "/" and i + 1 < n:
            if text[i + 1] == "/":
                j = text.find("\n", i)
                if j < 0:
                    j = n
                out.append(" " * (j - i))
                i = j
                continue
            if text[i + 1] == "*":
                j = text.find("*/", i + 2)
                if j < 0:
                    j = n
                out.append("".join("\n" if c == "\n" else " " for c in text[i:j]))
                i = min(j + 2, n)
                continue
        if ch == '"':
            out.append('""')
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    i += 1
                    break
                if text[i] == "\n":
                    out.append("\n")
                i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def scan(label, text, failures, line_offset=0):
    stripped = strip_code(text)
    for number, line in enumerate(stripped.splitlines(), start=1):
        for kind, pattern in PATTERNS:
            for match in pattern.finditer(line):
                token = match.group(0).strip()
                failures.append(
                    f"{label}:{number + line_offset}: {kind} `{token}`"
                )


def md_files():
    files = []
    for path in glob.glob("**/*.md", recursive=True):
        path = os.path.normpath(path)
        if any(path.startswith(skip) for skip in ROOT_MD_SKIP):
            continue
        files.append(path)
    return sorted(files)


def loi_files():
    files = []
    for base in LOI_DIRS:
        files.extend(glob.glob(os.path.join(base, "**", "*.loi"), recursive=True))
    return sorted(os.path.normpath(path) for path in files)


def main():
    failures = []

    for path in md_files():
        with open(path, encoding="utf-8") as handle:
            lines = handle.read().splitlines(keepends=True)
        i = 0
        while i < len(lines):
            if lines[i].strip() == "```loi":
                start = i
                block = []
                i += 1
                while i < len(lines) and lines[i].strip() != "```":
                    block.append(lines[i])
                    i += 1
                scan(path, "".join(block), failures, line_offset=start)
            i += 1

    for path in loi_files():
        with open(path, encoding="utf-8") as handle:
            scan(path, handle.read(), failures)

    if failures:
        for failure in failures:
            print(f"FALHA: {failure}")
        print(f"FALHA: {len(failures)} forma(s) antiga(s) de sintaxe.")
        return 1
    print("OK: sintaxe canonica respeitada.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
