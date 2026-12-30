$ErrorActionPreference = "Stop"
Set-Location -LiteralPath $PSScriptRoot
New-Item -ItemType Directory -Force .tools/rewrite | Out-Null
function Get-EditorFile($Path,$Url,$Digest) {
    if (!(Test-Path $Path)) {
        curl.exe --retry 2 -fsSL $Url -o $Path
        if ($LASTEXITCODE) { throw "Could not download $Path" }
    }
    if ((Get-FileHash $Path).Hash -ne $Digest) { throw "Checksum mismatch for $Path" }
}
Get-EditorFile .tools/editor.gguf 'https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/main/qwen2.5-0.5b-instruct-q4_0.gguf?download=true' 7671c0c304e6ce5a7fc577bcb12aba01e2c155cc2efd29b2213c95b18edaf6ed
Get-EditorFile .tools/llama.zip https://github.com/ggml-org/llama.cpp/releases/download/b8200/llama-b8200-bin-win-cpu-x64.zip b7b46feff95bb5bcf7756299f908264d63133d8d3f5781c25f9c7a4073724ff1
Get-EditorFile .tools/llama-src.zip https://codeload.github.com/ggml-org/llama.cpp/zip/refs/tags/b8200 6617519469EBAB65F2857663594056E55691FF96E7583D4DE6EFC27E239E1960
tar -xf .tools/llama-src.zip -C .tools "llama.cpp-b8200/include/*" "llama.cpp-b8200/ggml/include/*" "llama.cpp-b8200/LICENSE"
if ($LASTEXITCODE) { throw "Cannot extract headers" }
tar -xf .tools/llama.zip -C .tools/rewrite ggml.dll ggml-base.dll llama.dll libomp140.x86_64.dll "ggml-cpu-*.dll"
if ($LASTEXITCODE) { throw "Cannot extract runtime" }
Copy-Item .tools/llama.cpp-b8200/LICENSE .tools/rewrite/llama-LICENSE
Copy-Item .tools/editor.gguf .tools/rewrite/editor.gguf
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
& "$vs\Common7\Tools\Launch-VsDevShell.ps1" -Arch amd64 -HostArch amd64 -SkipAutomaticLocation
cl.exe /nologo /std:c++17 /O2 /EHsc /MD /I.tools/llama.cpp-b8200/include /I.tools/llama.cpp-b8200/ggml/include src-tauri/editor.cpp /Fo.tools/editor.obj /Fe.tools/rewrite/editor.exe
if ($LASTEXITCODE) { throw "Editor compilation failed" }
