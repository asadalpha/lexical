# Offline editing in Lexical

The default pipeline runs Silero speech detection, Whisper Base English transcription and a local Qwen2.5 0.5B Instruct editor. [Qwen Q4_0](https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF) weighs 428,730,208 bytes. Enabling offline dictation preloads Whisper and starts a persistent [llama.cpp CPU worker](https://github.com/ggml-org/llama.cpp/releases/tag/b8200) for AI editing modes. The worker resets its context before each edit and communicates over private pipes. Pausing dictation releases both models. Canceling an active edit stops the worker and the next edit can take longer. Transcription-only mode skips Qwen. Setup downloads the model once. Dictation does not need connectivity.

## While the shortcut is held

The microphone queues bounded blocks. The capture thread resamples them and feeds Silero complete 32 ms frames, flushing the remainder on release. During continuous speech, the inference thread runs Whisper on growing snapshots about every 1.5 seconds when available. A pause of approximately 200 ms triggers a draft with the selected cleanup. The checkmark appears once that draft passes the edit checks. Drafts only appear in Lexical and never enter history or the focused editor.

Release reuses the draft when the final speech range matches the same recording. If the matching draft contains raw text, Lexical schedules grammar correction directly. New speech triggers a fresh decode. Silero preserves 400 ms of lead-in and keeps weak frames close to confirmed speech. Escape cancels pending delivery. The live path uses local models exclusively. Groq remains a separate, manually selected mode with no streaming uploads.

## Minimal editing

Grammar and punctuation mode keeps the word order, fillers, names and numbers. It accepts punctuation, capitalization and a limited set of subject–verb agreement fixes. If an edit fails these checks, Lexical types the original transcript.

## Local model comparison

On ten short clips from the public Indian English MonsoonASR test split, Tiny English made 8 word errors, Base English made 6 and multilingual Base made 13 across 76 reference words. Warm CPU transcription ranged from 0.70–0.91 s for Tiny and 1.56–1.80 s for Base English. These timings exclude grammar correction and Windows insertion. This sample is too small to predict accuracy for an individual speaker.
## Research and design implications

### Parakeet comparison

[Parakeet Unified English 0.6B Q4](https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf) runs through Hex’s transcribe.cpp runtime in a local worker. The Rust app feeds it microphone samples while the shortcut is held. Whisper Base English remains the default and Parakeet is available in Settings after running `./prepare-parakeet.ps1`.

| CPU model | Word errors | Median after release | Range |
| --- | ---: | ---: | ---: |
| Parakeet Unified English | 1 / 76 | 719 ms | 407–1,266 ms |
| Whisper Base English | 6 / 76 | 1,819 ms | 1,247–2,471 ms |

The Rust replay paced ten Indian English clips from the [MonsoonASR test split](https://huggingface.co/datasets/VoiceArena/MonsoonASR-Open-ASR-leaderboard-en-IN) in 50 ms steps. The timer starts at the last sample and ends when final text reaches Rust. It excludes grammar correction and Windows insertion. The sample is small and the replay does not simulate a physical key or microphone. To reproduce, place mono 16 kHz PCM WAV files and same-name reference TXT files in `.tools/benchmark` and run `cargo test --manifest-path src-tauri/Cargo.toml compare_streaming_release -- --ignored --nocapture`.

- [GECToR, Omelianchuk et al., BEA 2020](https://aclanthology.org/2020.bea-1.16/) uses token-level transformations for grammar correction. Its results motivate comparing a specialized tagger if grammar-only latency dominates. A tagger alone would not cover free-form tone changes.
- [Robust ASR Error Correction with Conservative Data Filtering, EMNLP Industry 2024](https://aclanthology.org/2024.emnlp-industry.20/) reduced overcorrection by training models to leave unreliable examples unchanged. The experiments used Japanese ASR. Lexical uses runtime checks instead of reproducing that training method.
- [DRES, 2025 preprint](https://arxiv.org/abs/2509.20321) reports differences in how models trade off removing disfluencies against deleting fluent speech. This supports evaluating omissions independently from fluency. Lexical keeps a separate filler-only option.
- [Qwen2.5 Technical Report](https://arxiv.org/abs/2412.15115) describes the model family. It does not establish the reliability of this specific quantization for English dictation.

## Local evaluation

Run the Rust test suite with output enabled to reproduce the fixed examples in `editor::tests::real_model_edits`. The test uses text fixtures, so timings exclude microphone capture and ASR. Compare the raw and edited strings, acceptance decisions and time per call. The initial casual instruction invented a request to chat. The overlap check rejected it. The revised instruction asks for minimal changes. A separate number-format case changed “15 dollars” to “$15” and triggered review. Use the [validation sheet](validation.md) for a broader live test before treating these examples as accuracy estimates.
