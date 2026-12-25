#!/bin/sh
# Regenerate the tracked Loi bindings from their C headers.
# Fails (non-zero exit) if any generated file differs from the committed copy.
set -eu

cd "$(dirname "$0")/.."

GCC_INC=/usr/lib/gcc/x86_64-linux-gnu/13/include

# raylib
python3 tools/bindgen/bindgen.py \
    --header vendor/raylib/include/raylib.h \
    --include vendor/raylib/include \
    --include "$GCC_INC" \
    --flag=-target \
    --flag=x86_64-unknown-linux-gnu \
    --output vendor/raylib/raylib.loi \
    --shim vendor/raylib/raylib_shim.c \
    --skipped vendor/raylib/skipped.txt \
    --module raylib \
    --reproducible

# SDL2
python3 tools/bindgen/bindgen.py \
    --header vendor/sdl2/include/SDL2/SDL.h \
    --include vendor/sdl2/include \
    --include vendor/sdl2/include/SDL2 \
    --include "$GCC_INC" \
    --define SDL_DISABLE_IMMINTRIN_H \
    --define SDL_DISABLE_MMINTRIN_H \
    --define SDL_DISABLE_XMMINTRIN_H \
    --define SDL_DISABLE_EMMINTRIN_H \
    --define SDL_DISABLE_PMMINTRIN_H \
    --flag=-target \
    --flag=x86_64-unknown-linux-gnu \
    --output vendor/sdl2/sdl2.loi \
    --shim vendor/sdl2/sdl2_shim.c \
    --skipped vendor/sdl2/skipped.txt \
    --module sdl2 \
    --prefix SDL_ \
    --reproducible

# Sokol (one binding per header)
for header in vendor/sokol/sokol_*.h; do
    name=$(basename "$header" .h)
    # sokol_glue depends on sokol_gfx types and uses a wrapper header; skip here.
    if [ "$name" = "sokol_glue" ]; then
        continue
    fi
    python3 tools/bindgen/bindgen.py \
        --header "$header" \
        --output "vendor/sokol/${name}.loi" \
        --shim "vendor/sokol/${name}_shim.c" \
        --include "$GCC_INC" \
        --flag=-target \
        --flag=x86_64-unknown-linux-gnu
done
