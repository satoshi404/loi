#!/bin/sh
# Regenerate the tracked Loi bindings from their C headers.
# Each package's bindgen v2 metadata lives in vendor/<pkg>/bindings.json and
# already lists its headers, include dirs, defines, flags and output files.
set -eu

cd "$(dirname "$0")/.."

python3 - <<'PY'
import glob
import json
import os
import subprocess
import sys

for manifest in sorted(glob.glob("vendor/*/bindings.json")):
    with open(manifest, encoding="utf-8") as handle:
        data = json.load(handle)
    directory = os.path.dirname(manifest)
    generated = data.get("generated", {})
    module = data.get("module") or data["package"]
    output = os.path.join(directory, generated.get("loi", f"{module}.loi"))
    args = [
        sys.executable,
        "tools/bindgen/bindgen.py",
        "--bindings",
        manifest,
        "--output",
        output,
        "--reproducible",
    ]
    for field in ("skipped", "layout_check", "symbol_check"):
        value = generated.get(field)
        if value:
            args.extend([f"--{field.replace('_', '-')}", os.path.join(directory, value)])
    subprocess.run(args, check=True)
PY
