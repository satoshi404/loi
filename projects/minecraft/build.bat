@echo off
setlocal
REM Build script for Minecraft-like game in Loi with D3D12

set "PROJECT_DIR=%~dp0"
cd /d "%PROJECT_DIR%"

echo Building Minecraft-like game...
echo.

set "LOI=loi"
if exist "..\..\target\debug\loi.exe" set "LOI=..\..\target\debug\loi.exe"
if exist "..\..\target\release\loi.exe" set "LOI=..\..\target\release\loi.exe"

REM Generate Windows bindings if not present
if not exist "..\..\vendor\windows\windows.loi" (
    echo Generating Windows API bindings...
    python ..\..\tools\bindgen\bindgen.py ^
        --bindings ..\..\vendor\windows\bindings.json ^
        --output ..\..\vendor\windows\windows.loi ^
        --skipped ..\..\vendor\windows\skipped.txt ^
        --layout-check ..\..\vendor\windows\layout_check.c ^
        --symbol-check ..\..\vendor\windows\symbol_check.c
    if errorlevel 1 (
        echo Failed to generate Windows bindings
        exit /b 1
    )
)

REM Generate D3D12 bindings if not present
if not exist "..\..\vendor\d3d12\d3d12.loi" (
    echo Generating D3D12 bindings...
    python ..\..\tools\bindgen\bindgen.py ^
        --bindings ..\..\vendor\d3d12\bindings.json ^
        --output ..\..\vendor\d3d12\d3d12.loi ^
        --skipped ..\..\vendor\d3d12\skipped.txt ^
        --layout-check ..\..\vendor\d3d12\layout_check.c ^
        --symbol-check ..\..\vendor\d3d12\symbol_check.c
    if errorlevel 1 (
        echo Failed to generate D3D12 bindings
        exit /b 1
    )
)

REM Build the game
echo Building game executable...
"%LOI%" build minecraft.loi -o minecraft.exe ^
    --c-source ..\..\vendor\d3d12\d3d12_shim.c ^
    --c-source win_shim.c ^
    --cc-flag -I..\..\vendor\d3d12\include ^
    --cc-flag -ld3d12 ^
    --cc-flag -ldxgi ^
    --cc-flag -ldxguid ^
    --cc-flag -luser32 ^
    --cc-flag -lgdi32 ^
    --feature debug

if errorlevel 1 (
    echo Build failed
    exit /b 1
)

echo.
echo Build successful! Run with: .\minecraft.exe
