param([ValidateSet("dev","test","build","installer")][string]$Mode = "dev")
$ErrorActionPreference = "Stop"
Set-Location -LiteralPath $PSScriptRoot
if (Test-Path .tools/cargo/bin/cargo.exe) {
    $env:CARGO_HOME = "$PSScriptRoot\.tools\cargo"
    $env:RUSTUP_HOME = "$PSScriptRoot\.tools\rustup"
    $env:Path = "$env:CARGO_HOME\bin;$env:Path"
}
if ($Mode -eq "dev") {
    npm.cmd run tauri -- dev
} elseif ($Mode -eq "test") {
    cargo test --locked --manifest-path src-tauri/Cargo.toml
} elseif ($Mode -eq "installer") {
    if (!(Test-Path .tools/rewrite/editor.gguf) -or !(Test-Path .tools/rewrite/editor.exe)) {
        throw "Run prepare-editor.ps1 before building the installer."
    }
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$vs) { throw "Install the Visual Studio C++ x64 build tools first." }
    $crt = Get-ChildItem "$vs/VC/Redist/MSVC/*/x64/Microsoft.VC*.CRT" -Directory |
        Where-Object { $_.Parent.Parent.Name -match '^\d+(\.\d+)+$' } |
        Sort-Object { [version]$_.Parent.Parent.Name } -Descending |
        Select-Object -First 1
    if (!$crt) { throw "The Visual Studio x64 redistributable files could not be found." }
    New-Item -ItemType Directory -Force .tools/installer-crt | Out-Null
    $crtDlls = Get-ChildItem -LiteralPath $crt.FullName -Filter '*.dll' -File
    Copy-Item -LiteralPath $crtDlls.FullName -Destination .tools/installer-crt
    Copy-Item -LiteralPath $crtDlls.FullName -Destination .tools/rewrite
    npm.cmd run tauri -- build --ci --config src-tauri/installer.conf.json -- --locked
} else {
    npm.cmd run build
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    cargo build --locked --manifest-path src-tauri/Cargo.toml --features custom-protocol
}
exit $LASTEXITCODE
