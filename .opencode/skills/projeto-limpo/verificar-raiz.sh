#!/usr/bin/env bash
# Verifica se a raiz do repositório tem apenas as entradas permitidas.
set -u

root="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$root" || exit 1

allowed_files="AGENTS.md Cargo.toml Cargo.lock LICENSE-APACHE LICENSE-MIT README.md SINTAXE.md build.rs icon.svg .gitignore"
allowed_dirs=".git .github .opencode benchmark development editors examples src stdlib target tests tools vendor web website"

status=0
for entry in * .[!.]* ..?*; do
    [ -e "$entry" ] || continue
    if [ "$entry" = ".git" ]; then
        continue
    fi
    if [ -d "$entry" ]; then
        case " $allowed_dirs " in
            *" $entry "*) ;;
            *) echo "proibido (diretorio): $entry"; status=1 ;;
        esac
    else
        case " $allowed_files " in
            *" $entry "*) ;;
            *) echo "proibido (arquivo): $entry"; status=1 ;;
        esac
    fi
done

if [ "$status" -ne 0 ]; then
    echo "FALHA: a raiz contem entradas fora da lista permitida."
    exit 1
fi

echo "OK: raiz limpa."
exit 0
