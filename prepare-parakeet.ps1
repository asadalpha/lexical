# Optional offline recognizer. Run once from PowerShell before selecting Parakeet.
param([ValidateSet('debug','release')][string]$Profile='debug')
$ErrorActionPreference='Stop'
Set-Location -LiteralPath $PSScriptRoot
New-Item -ItemType Directory -Force .tools/parakeet | Out-Null
function Get-VerifiedAsset($Path,$Url,$Digest) {
    if (!(Test-Path $Path)) {
        curl.exe -fsSL --retry 2 $Url -o "$Path.download"
        if ($LASTEXITCODE) { throw "Download failed for $Path" }
        if ((Get-FileHash "$Path.download").Hash -ne $Digest) { throw "Digest mismatch for $Path" }
        Move-Item -LiteralPath "$Path.download" -Destination $Path
    }
    if ((Get-FileHash $Path).Hash -ne $Digest) { throw "Digest mismatch for $Path" }
}
Get-VerifiedAsset .tools/parakeet-runtime.tar.gz https://github.com/anomalyco/transcribe.cpp/releases/download/hex-prebuilt-20261226/transcribe-7e3eca5-windows-x86_64-vulkan.tar.gz b424aa7524ab279c011b5d9d5b495dd13deb66d44a3cc8fdc0d8d7d975b6ebbd
Get-VerifiedAsset .tools/parakeet/parakeet.gguf https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf/resolve/main/parakeet-unified-en-0.6b-Q4_K_M.gguf a8bf3de2b393bd14ead5a858c3748d5e3b07a20fdeabdd3b498fba4f463fa929
tar -xf .tools/parakeet-runtime.tar.gz -C .tools/parakeet --strip-components 1
if ($LASTEXITCODE) { throw 'Could not unpack the runtime' }
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
& "$vs\Common7\Tools\Launch-VsDevShell.ps1" -Arch amd64 -HostArch amd64 -SkipAutomaticLocation
cl.exe /nologo /std:c++17 /O2 /EHsc /MD /DTRANSCRIBE_STATIC /I.tools/parakeet/include src-tauri/parakeet.cpp /Fo.tools/parakeet/worker.obj /Fe.tools/parakeet/parakeet.exe /link /LIBPATH:.tools/parakeet/lib transcribe.lib ggml.lib ggml-cpu.lib ggml-vulkan.lib ggml-base.lib advapi32.lib vulkan-1.lib
if ($LASTEXITCODE) { throw 'Parakeet worker compilation failed' }
$target="src-tauri/target/$Profile/parakeet"
New-Item -ItemType Directory -Force $target | Out-Null
Copy-Item -LiteralPath .tools/parakeet/parakeet.exe,.tools/parakeet/parakeet.gguf -Destination $target
