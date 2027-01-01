# Minecraft in Loi — Windows API + D3D12

A Minecraft-like voxel game written entirely in **Loi**, using Windows API for window/input management and **Direct3D 12** for rendering. No C/C++ code — pure Loi with FFI bindings generated via bindgen.

## Features

- **Pure Loi**: Game logic, math, world generation, rendering commands all in Loi
- **Windows API**: Window creation, input handling, high-resolution timers
- **Direct3D 12**: Explicit GPU control, descriptor heaps, command queues, pipeline states
- **Voxel World**: Chunk-based terrain generation, block breaking/placing
- **First-person Camera**: Mouse look, WASD movement, jumping
- **Dynamic Meshing**: Chunk mesh regeneration on block changes

## Architecture

```
projects/minecraft/
├── minecraft.loi      # Main game (2000+ lines)
├── build.bat          # Windows batch build script
├── build.ps1          # PowerShell build script
└── README.md

vendor/
├── windows/           # Windows API bindings
│   ├── bindings.json  # bindgen config
│   ├── include/
│   │   └── windows_core.h  # Core Windows API subset
│   ├── windows.loi    # Generated Loi bindings
│   ├── layout_check.c # C layout verification
│   └── symbol_check.c # Symbol existence check
└── d3d12/             # D3D12 + DXGI bindings
    ├── bindings.json
    ├── include/
    │   └── d3d12_core.h   # Core D3D12/DXGI API subset
    ├── d3d12.loi
    ├── layout_check.c
    └── symbol_check.c
```

## Prerequisites

- **Windows 10/11** (x64)
- **Windows SDK** (10.0.19041.0 or later)
- **Visual Studio 2022** with C++ workload (for `clang`, `link`, libraries)
- **Loi compiler** (built from this repo)
- **Python 3.10+** (for bindgen)
- **Clang** with JSON AST support

## Building

### Quick Start (PowerShell)
```powershell
cd projects/minecraft
./build.ps1
```

### Quick Start (Batch)
```cmd
cd projects/minecraft
build.bat
```

### Manual Build Steps

1. **Generate Windows bindings:**
    ```bash
    python ../../tools/bindgen/bindgen.py \
        --bindings ../../vendor/windows/bindings.json \
        --output ../../vendor/windows/windows.loi \
        --skipped ../../vendor/windows/skipped.txt \
        --layout-check ../../vendor/windows/layout_check.c \
        --symbol-check ../../vendor/windows/symbol_check.c
    ```

2. **Generate D3D12 bindings:**
    ```bash
    python ../../tools/bindgen/bindgen.py \
        --bindings ../../vendor/d3d12/bindings.json \
        --output ../../vendor/d3d12/d3d12.loi \
        --skipped ../../vendor/d3d12/skipped.txt \
        --layout-check ../../vendor/d3d12/layout_check.c \
        --symbol-check ../../vendor/d3d12/symbol_check.c
    ```

3. **Build the game:**
    ```bash
    loi build minecraft.loi -o minecraft \
        --c-source ../../vendor/windows/layout_check.c \
        --c-source ../../vendor/windows/symbol_check.c \
        --c-source ../../vendor/d3d12/layout_check.c \
        --c-source ../../vendor/d3d12/symbol_check.c \
        --cc-flag -I../../vendor/windows/include \
        --cc-flag -I../../vendor/d3d12/include \
        --link-flag -ld3d12 --link-flag -ldxgi --link-flag -ldxguid \
        --feature debug
    ```

    > **Note**: `--feature debug` enables the `@cfg(feature = "debug")` block in the code that activates the D3D12 debug layer. Remove for release builds.

## Controls

| Key/Action | Function |
|------------|----------|
| `W` `A` `S` `D` | Move forward/left/back/right |
| `Space` | Jump |
| `Mouse` | Look around |
| `Left Click` | Break block |
| `Right Click` | Place block |
| `1`-`6` | Select block type (Grass, Dirt, Stone, Sand, Wood, Leaves) |
| `ESC` | Toggle mouse capture / Quit |

## Game Systems

### World
- **Chunk size**: 16×16×16 blocks
- **World height**: 64 blocks
- **Terrain**: Procedural using sine waves
- **Max chunks**: 256 (hash-based lookup)

### Rendering
- **Triple-buffered** swap chain (FLIP_DISCARD)
- **Descriptor heaps**: RTV (3), DSV (1)
- **Root signature**: Single CBV for view-projection matrix
- **Pipeline**: Basic triangle rasterization with depth test
- **Depth format**: D32_FLOAT

### Camera
- **Perspective**: 70° FOV, 0.1–1000m range
- **View matrix**: Look-at from position + yaw/pitch
- **Mouse sensitivity**: 0.003 rad/pixel

### Input
- **Keyboard**: `GetAsyncKeyState` polling
- **Mouse**: `WM_MOUSEMOVE` + `WM_LBUTTONDOWN/UP` + `WM_RBUTTONDOWN/UP`
- **Cursor locking**: `ShowCursor` + manual delta tracking

## Extending

### Adding New Block Types
1. Add constant in minecraft.loi:
   ```loi
   open BLOCK_MYBLOCK: i32 <- 8
   ```
2. Add color in `block_color` flow
3. Update `is_block_transparent` if needed

### Adding Shaders
1. Write HLSL shaders (`.hlsl`)
2. Compile with `D3DCompile` at runtime or precompile with `dxc`
3. Update `renderer_init` pipeline state with shader bytecode

### Adding Textures
1. Create descriptor heap: `D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV`
2. Create shader resource views for textures
3. Update root signature with SRV descriptor table
4. Sample in pixel shader

## Troubleshooting

### "Failed to generate bindings"
- Ensure Clang is in PATH: `clang --version`
- Windows SDK installed: check `C:\Program Files (x86)\Windows Kits\10\Include`
- Try: `python -m pip install --upgrade clang`

### "D3D12CreateDevice failed"
- Update GPU drivers
- Ensure hardware supports D3D12 Feature Level 12_0
- Try WARP adapter: enumerate adapters and select `Microsoft Basic Render Driver`

### "Linker errors: unresolved symbols"
- Run bindgen again to regenerate `symbol_check.c`
- Ensure `d3d12.lib`, `dxgi.lib`, `dxguid.lib` are linked
- Check Library Directories in Visual Studio

### "Access violation in D3D12"
- Enable D3D12 Debug Layer (build with `--feature debug` to activate)
- Run with `dxcpl.exe` (DirectX Control Panel) for more validation
- Check `ID3D12InfoQueue` messages

### "Conditional compilation not working"
- Loi uses `@cfg(feature = "debug")` not `#if DEBUG`
- Pass `--feature debug` to `loi build` (see build scripts)

## Performance Notes

- **Frustum culling**: Not implemented (easy to add)
- **Face culling**: Only renders faces adjacent to transparent blocks
- **Mesh updates**: Full chunk rebuild on any block change (could be incremental)
- **No instancing**: Each chunk = separate draw call
- **No texture atlas**: Uses vertex colors only

## License

MIT License — see LICENSE in repo root.

## Credits

- **Loi language**: https://github.com/loi-lang/loi
- **bindgen**: Custom Python script using Clang AST
- **D3D12 patterns**: Based on Microsoft DirectX samples