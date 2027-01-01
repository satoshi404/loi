#!/usr/bin/env pwsh
# Build script for Minecraft-like game in Loi with D3D12

$ErrorActionPreference = "Stop"
$ProjectDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
Set-Location $ProjectDir

Write-Host "Building Minecraft-like game..." -ForegroundColor Cyan
Write-Host ""

$Loi = "loi"
if (Test-Path "..\..\target\debug\loi.exe") { $Loi = (Resolve-Path "..\..\target\debug\loi.exe").Path }
if (Test-Path "..\..\target\release\loi.exe") { $Loi = (Resolve-Path "..\..\target\release\loi.exe").Path }

# Generate Windows bindings if not present
$WindowsBindings = Join-Path $ProjectDir "..\..\vendor\windows\windows.loi"
if (-not (Test-Path $WindowsBindings)) {
    Write-Host "Generating Windows API bindings..." -ForegroundColor Yellow
    python ..\..\tools\bindgen\bindgen.py `
        --bindings ..\..\vendor\windows\bindings.json `
        --output ..\..\vendor\windows\windows.loi `
        --skipped ..\..\vendor\windows\skipped.txt `
        --layout-check ..\..\vendor\windows\layout_check.c `
        --symbol-check ..\..\vendor\windows\symbol_check.c
    if ($LASTEXITCODE -ne 0) { throw "Failed to generate Windows bindings" }
}

# Generate D3D12 bindings if not present
$D3D12Bindings = Join-Path $ProjectDir "..\..\vendor\d3d12\d3d12.loi"
if (-not (Test-Path $D3D12Bindings)) {
    Write-Host "Generating D3D12 bindings..." -ForegroundColor Yellow
    python ..\..\tools\bindgen\bindgen.py `
        --bindings ..\..\vendor\d3d12\bindings.json `
        --output ..\..\vendor\d3d12\d3d12.loi `
        --skipped ..\..\vendor\d3d12\skipped.txt `
        --layout-check ..\..\vendor\d3d12\layout_check.c `
        --symbol-check ..\..\vendor\d3d12\symbol_check.c
    if ($LASTEXITCODE -ne 0) { throw "Failed to generate D3D12 bindings" }
}

Write-Host "Building game executable..." -ForegroundColor Green
& $Loi build minecraft.loi -o minecraft.exe `
    --c-source ..\..\vendor\d3d12\d3d12_shim.c `
    --c-source win_shim.c `
    --cc-flag -I..\..\vendor\d3d12\include `
    --cc-flag -ld3d12 `
    --cc-flag -ldxgi `
    --cc-flag -ldxguid `
    --cc-flag -luser32 `
    --cc-flag -lgdi32 `
    --feature debug

if ($LASTEXITCODE -ne 0) { throw "Build failed" }

Write-Host ""
Write-Host "Build successful! Run with: .\minecraft.exe" -ForegroundColor Cyan
