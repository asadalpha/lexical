# Lexical

Offline push-to-talk dictation for Windows. Hold **Right Ctrl** to speak and release to type into the focused app. Lexical can fix grammar and punctuation locally while keeping your wording.

[Website and demo](https://asadalpha.github.io/lexical/) · [Architecture](docs/architecture.md)

## Build

Requires Windows x64, PowerShell 7, Node.js, Rust MSVC, Visual Studio C++ build tools, CMake, Ninja, and WebView2. The setup scripts download the models and build the native runtimes.

```powershell
npm ci
.\prepare-offline.ps1
.\prepare-editor.ps1
.\lexical.ps1 build
```

Run `src-tauri\target\debug\lexical.exe` with its adjacent `rewrite` folder. Pick a microphone in **General**, enable dictation, and try it in Notepad.

`.\lexical.ps1 dev` starts development mode, `.\lexical.ps1 test` runs the Rust tests, and `.\lexical.ps1 installer` packages the Windows setup EXE.

## Models and storage

Whisper Base English is the default. Run `.\prepare-parakeet.ps1` to add Parakeet locally. Qwen handles optional grammar cleanup. Audio stays in memory, and transcript history is opt-in. Groq is a separate cloud mode.
