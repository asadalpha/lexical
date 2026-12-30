# Lexical architecture

Lexical is a Windows desktop app. A React settings window talks to a Rust process through Tauri IPC. Rust owns capture, inference orchestration, and text insertion. The default dictation path runs on-device. The GitHub Pages site is a separate static site with a simulated demo.

## System diagram

```mermaid
flowchart TB
    MIC["Windows microphone"]
    KEYS["Right Ctrl or F13"]
    WINDOW["Focused Windows editor"]
    CLOUD["Groq HTTPS API<br/>Opt-in cloud mode"]

    subgraph APP["Lexical desktop · on-device"]
        UI["React settings and history<br/>WebView2 + localStorage"]
        CORE["Rust dictation worker<br/>Session, mic test, status and delivery"]
        INPUT["Win32 keyboard hook<br/>Start, stop and cancel"]
        PCM["CPAL + Rubato + Silero<br/>Capture, resample and detect speech"]
        PILL["Win32 waveform<br/>Mic level and recording state"]
        ENGINE["Local inference thread<br/>Whisper.cpp and editor client"]
        PARA["Parakeet child process<br/>Optional streaming recognition"]
        EDIT["Qwen child process<br/>Optional grammar cleanup"]
        DB[("SQLite<br/>Opt-in transcript history")]
    end

    KEYS --> INPUT --> CORE
    MIC --> PCM
    PCM -->|"16 kHz PCM and speech bounds"| CORE
    UI <-->|"Tauri IPC"| CORE
    CORE -->|"Status and level"| PILL
    CORE <-->|"Decode or edit"| ENGINE
    CORE <-->|"PCM chunks and final text"| PARA
    ENGINE <-->|"Transcript and corrected text"| EDIT
    CORE <-->|"Read or save transcripts"| DB
    CORE -->|"Focus-checked SendInput"| WINDOW
    CORE <-.->|"Trimmed audio or transcript"| CLOUD

    classDef surface fill:#edf3ff,stroke:#7795cb,color:#152540
    classDef work fill:#e9f7f2,stroke:#649a87,color:#18362d
    classDef external fill:#fff1e6,stroke:#c28f6b,color:#59382a
    class UI,INPUT,PILL,DB surface
    class CORE,PCM,ENGINE,PARA,EDIT work
    class CLOUD external
```

## Dictation from press to release

```mermaid
flowchart TB
    ARM["Enable dictation<br/>Validate settings and queue local model warm-up"]
    PRESS["Press Right Ctrl or F13<br/>Capture session ID and foreground window"]
    START["Confirm external target<br/>Open selected microphone"]
    HOLD["While held<br/>Drain audio blocks, resample and scan for speech"]
    DRAFT["Whisper schedules rolling drafts<br/>Optional cleanup at a pause"]
    STREAM["Parakeet streams full PCM<br/>New frames go to the warm worker"]
    UP["Release shortcut<br/>Close stream, flush tail, finalize VAD and check session"]
    CANCEL["Stop with status<br/>No insertion"]
    MODE{"Speech engine"}
    WHISPER["Whisper<br/>Reuse a matching draft or decode the final speech window"]
    PARA["Parakeet<br/>Send remaining PCM and request final text"]
    CLEAN["Local cleanup if enabled<br/>Reuse a corrected draft or run Qwen and validate edits"]
    GROQ["Groq<br/>Send trimmed WAV and vocabulary<br/>Optionally send returned text for cleanup"]
    WORDS["Apply vocabulary replacements"]
    SAFE{"Same target and valid session?<br/>Modifiers released?"}
    SEND["Send Unicode input events"]
    OUT["Keep latest transcript and result status<br/>Offer manual copy on failed delivery"]
    HIST[("Save transcript and metadata<br/>if history is enabled")]

    ARM --> PRESS --> START --> HOLD
    START -->|"Mic or target unavailable"| CANCEL
    HOLD -->|"Whisper"| DRAFT
    HOLD -->|"Parakeet"| STREAM
    HOLD -->|"Key released"| UP
    HOLD -->|"Escape, timeout or capture failure"| CANCEL
    UP -->|"Canceled or no sustained speech"| CANCEL
    UP -->|"Valid speech"| MODE
    MODE -->|"Default local"| WHISPER --> CLEAN
    MODE -->|"Optional local"| PARA --> CLEAN
    MODE -->|"Opt-in cloud"| GROQ
    CLEAN --> WORDS
    GROQ --> WORDS
    WORDS --> SAFE
    SAFE -->|"Yes"| SEND
    SAFE -->|"Blocked"| OUT
    SEND -->|"Complete or partial insertion"| OUT
    OUT --> HIST

    classDef input fill:#edf3ff,stroke:#7795cb,color:#152540
    classDef local fill:#e9f7f2,stroke:#649a87,color:#18362d
    classDef branch fill:#fff1e6,stroke:#c28f6b,color:#59382a
    class ARM,PRESS,START,HOLD,UP,OUT,HIST input
    class DRAFT,STREAM,WHISPER,PARA,CLEAN,WORDS,SEND local
    class CANCEL,GROQ branch
```

- **Streaming audio.** The capture callback downmixes input into mono blocks and queues them for Rust. The worker drains them, resamples to 16 kHz, and tracks Silero speech bounds. Windows device selection applies to both recording and the separate 15-second mic level test.
- **Whisper while speaking.** The inference thread can decode while capture continues. Lexical reuses an eligible draft only when its sample range matches the final speech window. Later speech or a changed endpoint can require a fresh decode. This is why latency varies with the length of the utterance and its pauses.
- **Parakeet while speaking.** Rust sends PCM chunks through local pipes and asks for final text on release. Silero still verifies that the recording contains sustained speech. Parakeet receives the full PCM stream while Whisper and Groq use the detected speech window.
- **Text delivery.** Local cleanup falls back to the raw transcript if the editor fails or its changes fail validation. The final vocabulary pass applies whole-word and phrase replacements. Rust compares the saved window, focused control, and process with the current target before invoking `SendInput`. Its return count tells Lexical how many events Windows accepted. Partial delivery can occur.
- **Cancellation.** Escape and disarming invalidate the session. The recording also ends after 30 seconds or when the input fails. A canceled cloud request can still have reached Groq.

## Data and process boundaries

| Component | Owns |
| --- | --- |
| [React settings](../src/main.tsx) | Preferences, vocabulary, onboarding, mic picker, live draft view, and history controls. Reads Rust status about every 200 ms. |
| [Rust application and capture worker](../src-tauri/src/main.rs) | Runtime settings, one active dictation session, mic test, model choice, finalization, and status. |
| [Windows input](../src-tauri/src/input.rs) and [overlay](../src-tauri/src/overlay.rs) | Keyboard events, focus validation, Unicode delivery, and the non-activating waveform. The waveform reads status and level without owning audio capture. |
| [Local inference](../src-tauri/src/live.rs) and [native bridge](../src-tauri/src/local.rs) | Speculative Whisper decoding, draft reuse, Silero bindings, and coordination of optional Qwen cleanup. |
| [Editor worker](../src-tauri/src/editor.rs) and [Parakeet worker](../src-tauri/src/parakeet.rs) | Separate local processes with length-prefixed pipe messages. Qwen receives transcript text. Parakeet receives PCM and returns transcript text. |
| [History](../src-tauri/src/history.rs) | Final text, timestamp, mode, speech duration, model, application when available, processing label, and latency from key release through delivery attempt. Entries can be saved even when insertion fails. |

WebView localStorage holds preferences and vocabulary. The current recording and latest result live in memory. Audio is never written to disk by the dictation path. When transcript saving is enabled, history goes to `%APPDATA%\WinFlow\history.sqlite3`. Retention is applied when listing or saving history and when changing the retention option.

Lexical keeps the original Windows app identifier, preference keys, and history location so existing profiles survive the rename.

Groq is the runtime network boundary. When chosen, the Rust client sends trimmed WAV audio and vocabulary hints for transcription. With cleanup enabled, it also sends transcript text and vocabulary. The API key comes from input or the environment and is held in Rust settings. The local workers receive neither the key nor network requests from the app.

## Build and distribution

```mermaid
flowchart LR
    REACT["React and TypeScript"] --> VITE["Vite desktop bundle"]
    RUST["Rust and C++"] --> TAURI["Tauri Windows executable"]
    VITE --> TAURI
    PREP["prepare-offline.ps1<br/>Whisper weights and Silero"] --> TAURI
    EDITOR["prepare-editor.ps1<br/>Qwen GGUF and runtime"] --> NSIS["Windows x64 NSIS installer"]
    TAURI --> NSIS
    WEBVIEW["Offline WebView2 setup"] --> NSIS
    OPTIONAL["prepare-parakeet.ps1<br/>Optional Parakeet worker and model"] --> SIDECAR["parakeet/ beside the executable"]
    SITE["docs/ HTML, CSS, JavaScript and assets"] --> PAGES["GitHub Pages site and simulated demo"]
```

The default installer includes Whisper and Silero in the desktop executable and the Qwen model and editor in the adjacent `rewrite/` directory. Parakeet is prepared separately. Optional local acceleration hooks exist for Whisper and Parakeet. Windows shortcuts, microphone capture, overlay, and text insertion are the platform-specific pieces to revisit for a future mobile app.
