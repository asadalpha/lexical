$ErrorActionPreference = "Stop"
Set-Location -LiteralPath $PSScriptRoot
New-Item -ItemType Directory -Force .tools | Out-Null
function Get-VerifiedAsset($File,$Url,$Hash) {
    if (!(Test-Path $File)) {
        curl.exe -fsSL --retry 2 $Url -o $File
        if ($LASTEXITCODE) { throw "Download failed for $File" }
    }
    if ((Get-FileHash $File).Hash -ne $Hash) { throw "Unexpected checksum for $File" }
}
Get-VerifiedAsset .tools/tiny.bin https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.en-q5_1.bin C77C5766F1CEF09B6B7D47F21B546CBDDD4157886B3B5D6D4F709E91E66C7C2B
Get-VerifiedAsset .tools/base.en.bin https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en-q5_1.bin 4BAF70DD0D7C4247BA2B81FAFD9C01005AC77C2F9EF064E00DCF195D0E2FDD2F
Get-VerifiedAsset .tools/base.bin https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin 422F1AE452ADE6F30A004D7E5C6A43195E4433BC370BF23FAC9CC591F01A8898
Get-VerifiedAsset .tools/silero.bin https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v6.2.0.bin 2AA269B785EEB53A82983A20501DDF7C1D9C48E33AB63A41391AC6C9F7FB6987
Get-VerifiedAsset .tools/whisper.zip https://codeload.github.com/ggml-org/whisper.cpp/zip/refs/tags/v1.9.6 B30A7EB598A85356D85EF31E1116B2DD22EDEEB45393262CC2EE40BA64745011
if (!(Test-Path .tools/whisper.cpp-1.9.6/CMakeLists.txt)) {
    tar -xf .tools/whisper.zip -C .tools
    if ($LASTEXITCODE) { throw "Could not extract whisper.cpp" }
}
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
$cmake = "$vs\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe"
if (!(Test-Path $cmake)) { $cmake = "cmake.exe" }
& "$vs\Common7\Tools\Launch-VsDevShell.ps1" -Arch amd64 -HostArch amd64 -SkipAutomaticLocation
$avx = if ([System.Runtime.Intrinsics.X86.Avx2]::IsSupported -and [System.Runtime.Intrinsics.X86.Fma]::IsSupported) { "ON" } else { "OFF" }
& $cmake -G Ninja -S .tools/whisper.cpp-1.9.6 -B .tools/whisper-build -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_EXAMPLES=OFF -DWHISPER_BUILD_SERVER=OFF -DGGML_OPENMP=OFF -DGGML_NATIVE=OFF "-DGGML_AVX2=$avx" "-DGGML_AVX=$avx" "-DGGML_FMA=$avx" "-DGGML_F16C=$avx" -DGGML_BMI2=OFF
if ($LASTEXITCODE) { throw "Whisper configuration failed" }
& $cmake --build .tools/whisper-build --parallel 4 --target whisper
if ($LASTEXITCODE) { throw "Whisper compilation failed" }
