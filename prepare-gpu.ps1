param([ValidateSet('debug','release')][string]$Profile='debug')
$ErrorActionPreference='Stop'
Set-Location -LiteralPath $PSScriptRoot
New-Item -ItemType Directory -Force .tools | Out-Null
$zip='.tools/whisper-gpu.zip'
if (!(Test-Path $zip)){
    curl.exe -fsSL --retry 2 https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-win-cuda-12.4.0-x64.zip -o $zip
    if ($LASTEXITCODE){throw "CUDA download failed"}
}
if ((Get-FileHash $zip).Hash -ne '34f872ce724ca1ff0a4afca481853e5ee74250f8cb22153e499f953562846039'){throw "Unexpected runtime checksum"}
$dest="src-tauri/target/$Profile/cuda"
New-Item -ItemType Directory -Force $dest | Out-Null
tar -xf $zip -C $dest --strip-components 1 'Release/ggml*.dll' 'Release/whisper.dll' 'Release/cu*.dll' 'Release/nvrtc*.dll'
if ($LASTEXITCODE){throw "CUDA runtime extraction failed"}
