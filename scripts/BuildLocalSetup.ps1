# SPDX-License-Identifier: AGPL-3.0-or-later
param([Parameter(Mandatory)][string]$Bundle, [Parameter(Mandatory)][string]$Output)
$ErrorActionPreference = "Stop"
$files = @(Get-Item "$Bundle/CutSky.exe", "$PSScriptRoot/../LICENSE", "$PSScriptRoot/../THIRD_PARTY_NOTICES.md", "$PSScriptRoot/../CUTSKY.md")
$files += @(Get-ChildItem -LiteralPath $Bundle -File -Filter "*.dll")
$files += Get-Item "$PSScriptRoot/../docs/CutSky-Guide.html", "$PSScriptRoot/../src/crates/concat-text/fonts/LICENSE-NotoSansTelugu.txt"
$edge = Join-Path $Bundle 'edge_tts-7.4.3-py3-none-any.whl'
if (Test-Path -LiteralPath $edge) { $files += @(Get-Item -LiteralPath $edge) }
foreach ($model in 'slimsam-77-encoder.onnx','slimsam-77-decoder.onnx','SlimSAM-NOTICE.txt','Apache-2.0.txt') {
    $path = Join-Path $Bundle $model
    if (Test-Path -LiteralPath $path) { $files += @(Get-Item -LiteralPath $path) }
}
$resources = $files | ForEach-Object { "/resource:$($_.FullName),$($_.Name)" }
& "$env:WINDIR/Microsoft.NET/Framework64/v4.0.30319/csc.exe" /nologo "/win32icon:$PSScriptRoot/../assets/icons/cutsky.ico" /platform:x64 /target:winexe "/out:$([IO.Path]::GetFullPath($Output))" /reference:Microsoft.CSharp.dll /reference:System.Windows.Forms.dll $resources (Join-Path $PSScriptRoot "LocalSetup.cs")
if ($LASTEXITCODE -ne 0) { throw "Setup compilation failed" }

