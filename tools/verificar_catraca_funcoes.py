#!/usr/bin/env python3
"""Catraca de tamanho das funcoes .rs (limite de 100 linhas).

A lista fica em tools/ratchet_funcoes.tsv, formato:
    caminho<TAB>nome#ocorrencia<TAB>maximo

Regras:
- funcao listada acima do maximo: falha (aumentar o maximo exige aprovacao);
- funcao listada que encolheu: falha e informa o novo maximo;
- funcao listada com 100 linhas ou menos: falha e pede remocao da linha;
- funcao nao listada acima de 100 linhas: falha;
- caminho ou funcao listada que nao existe: falha.

Use --gerar para reescrever a linha de base com as funcoes atuais (apenas na
criacao da lista ou ao baixar um maximo).
"""

import glob
import os
import re
import sys

LIMIT = 100
LIST = "tools/ratchet_funcoes.tsv"
FN_RE = re.compile(r"\bfn\s+(\w+)")


def functions_in(path):
    """Lista (chave, linhas) das funcoes do arquivo, em ordem de declaracao."""
    with open(path, encoding="utf-8") as handle:
        lines = handle.read().splitlines()
    found = []
    seen = {}
    i = 0
    while i < len(lines):
        match = FN_RE.search(lines[i])
        if match:
            k = i
            while k < len(lines) and "{" not in lines[k]:
                k += 1
            end = None
            if k < len(lines):
                depth = 0
                for idx in range(k, len(lines)):
                    for ch in lines[idx]:
                        if ch == "{":
                            depth += 1
                        elif ch == "}":
                            depth -= 1
                    if depth == 0 and idx >= k:
                        end = idx
                        break
            if end is not None:
                name = match.group(1)
                seen[name] = seen.get(name, 0) + 1
                key = f"{path}:{name}#{seen[name]}"
                found.append((key, end - i + 1))
                i = end
        i += 1
    return found


def scan_tree():
    functions = []
    paths = []
    for root, dirs, files in os.walk("."):
        dirs[:] = sorted(d for d in dirs if d not in ("target", ".git"))
        for name in sorted(files):
            if name.endswith(".rs"):
                paths.append(os.path.normpath(os.path.join(root, name)))
    for path in sorted(paths):
        functions.extend(functions_in(path))
    return functions


def generate():
    rows = []
    for key, span in scan_tree():
        if span > LIMIT:
            path, rest = key.rsplit(":", 1)
            rows.append(f"{path}\t{rest}\t{span}")
    with open(LIST, "w", encoding="utf-8") as handle:
        for row in rows:
            handle.write(row + "\n")
    print(f"baseline gravada em {LIST} ({len(rows)} funcoes)")
    return 0


def check():
    status = 0
    listed = set()
    expected = {}
    if not os.path.isfile(LIST):
        print(f"FALHA: {LIST} nao existe.")
        return 1

    current = dict(scan_tree())

    with open(LIST, encoding="utf-8") as handle:
        for raw in handle:
            line = raw.rstrip("\n")
            if not line or line.lstrip().startswith("#"):
                continue
            parts = line.split("\t")
            if len(parts) != 3 or not parts[2].isdigit():
                print(f"FALHA: linha invalida em {LIST}: {line}")
                status = 1
                continue
            path, rest, max_text = parts
            maximum = int(max_text)
            key = f"{path}:{rest}"
            listed.add(key)
            if not os.path.isfile(path):
                print(f"FALHA: {path} esta em {LIST} mas nao existe.")
                status = 1
                continue
            if key not in current:
                print(f"FALHA: funcao {rest} de {path} esta em {LIST} mas nao existe.")
                status = 1
                continue
            span = current[key]
            if span <= LIMIT:
                print(
                    f"FALHA: {rest} em {path} tem {span} linhas (<= {LIMIT}). "
                    f"Remova a linha de {LIST}."
                )
                status = 1
            elif span > maximum:
                print(
                    f"FALHA: {rest} em {path} cresceu para {span} linhas "
                    f"(maximo {maximum}). Diminua a funcao; aumentar o maximo "
                    "exige aprovacao."
                )
                status = 1
            elif span < maximum:
                print(
                    f"FALHA: {rest} em {path} encolheu para {span} linhas. "
                    f"Baixe o maximo de {maximum} para {span} em {LIST}."
                )
                status = 1
            expected[key] = maximum

    for key, span in current.items():
        if span <= LIMIT or key in listed:
            continue
        path, rest = key.rsplit(":", 1)
        print(
            f"FALHA: {rest} em {path} tem {span} linhas e nao esta em {LIST}. "
            "Divida a funcao ou adicione a linha."
        )
        status = 1

    if status:
        return 1
    print("OK: catraca de funcoes respeitada.")
    return 0


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--gerar":
        sys.exit(generate())
    sys.exit(check())
