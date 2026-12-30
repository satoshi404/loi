#!/usr/bin/env bash
# Catraca de tamanho dos arquivos .rs do repositorio.
#
# Regras (lista em tools/ratchet.tsv, formato caminho<TAB>maximo):
# - arquivo listado acima do maximo: falha (aumentar o maximo exige aprovacao);
# - arquivo listado que encolheu: falha e informa o novo maximo;
# - arquivo listado que ficou com 800 linhas ou menos: falha e pede remocao;
# - arquivo .rs nao listado acima de 800 linhas: falha;
# - caminho listado que nao existe: falha.
set -u

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root" || exit 1

list="tools/ratchet.tsv"
limit=800
status=0
declare -A listed=()

if [ ! -f "$list" ]; then
    echo "FALHA: $list nao existe."
    exit 1
fi

while IFS=$'\t' read -r path max || [ -n "${path:-}" ]; do
    case "$path" in ''|'#'*) continue ;; esac
    if [ -z "${max:-}" ] || ! [[ "$max" =~ ^[0-9]+$ ]]; then
        echo "FALHA: linha invalida em $list: $path"
        status=1
        continue
    fi
    listed["$path"]=1
    if [ ! -f "$path" ]; then
        echo "FALHA: $path esta em $list mas nao existe."
        status=1
        continue
    fi
    lines="$(awk 'END { print NR }' "$path")"
    if [ "$lines" -le "$limit" ]; then
        echo "FALHA: $path tem $lines linhas (<= $limit). Remova a linha de $list."
        status=1
    elif [ "$lines" -gt "$max" ]; then
        echo "FALHA: $path cresceu para $lines linhas (maximo $max). Diminua o arquivo; aumentar o maximo exige aprovacao."
        status=1
    elif [ "$lines" -lt "$max" ]; then
        echo "FALHA: $path encolheu para $lines linhas. Baixe o maximo de $max para $lines em $list."
        status=1
    fi
done < "$list"

while IFS= read -r path; do
    [ -z "$path" ] && continue
    if [ -n "${listed[$path]:-}" ]; then
        continue
    fi
    lines="$(awk 'END { print NR }' "$path")"
    if [ "$lines" -gt "$limit" ]; then
        echo "FALHA: $path tem $lines linhas e nao esta em $list. Adicione ou divida o arquivo."
        status=1
    fi
done < <(find . -path ./target -prune -o -path ./.git -prune -o -name '*.rs' -type f -print | sed 's|^\./||' | sort)

if [ "$status" -ne 0 ]; then
    exit 1
fi
echo "OK: catraca de tamanho respeitada."
exit 0
