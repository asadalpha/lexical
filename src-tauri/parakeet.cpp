#include <transcribe.h>
#include <transcribe/parakeet.h>
#include <cstdint>
#include <cstdio>
#include <fcntl.h>
#include <io.h>
#include <memory>
#include <vector>

// The Rust app manages capture and this worker's lifetime. A separate process
// keeps transcribe.cpp's GGML symbols separate from whisper.cpp's.
int main(int argc, char **) {
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
    transcribe_model_load_params model;
    transcribe_model_load_params_init(&model);
    model.backend = argc > 1 ? TRANSCRIBE_BACKEND_VULKAN : TRANSCRIBE_BACKEND_CPU;
    transcribe_session_params options;
    transcribe_session_params_init(&options);
    options.n_threads = 6;
    transcribe_session *ptr = nullptr;
    if (transcribe_open("parakeet.gguf", &model, &options, &ptr) != TRANSCRIBE_OK) return 1;
    std::unique_ptr<transcribe_session, decltype(&transcribe_close)> session(ptr, transcribe_close);
    transcribe_run_params run;
    transcribe_run_params_init(&run);
    run.language = "en";
    transcribe_stream_params stream;
    transcribe_stream_params_init(&stream);
    transcribe_parakeet_buffered_stream_ext ext;
    transcribe_parakeet_buffered_stream_ext_init(&ext);
    stream.family = &ext.ext;
    uint32_t count;
    std::vector<float> pcm;
    while (fread(&count, sizeof(count), 1, stdin) == 1) {
        if (count == UINT32_MAX) {
            transcribe_stream_reset(ptr);
            if (transcribe_stream_begin(ptr, &run, &stream) != TRANSCRIBE_OK) return 2;
        } else if (count == 0) {
            if (transcribe_stream_finalize(ptr, nullptr) != TRANSCRIBE_OK) return 3;
            transcribe_stream_text result;
            transcribe_stream_text_init(&result);
            if (transcribe_stream_get_text(ptr, &result) != TRANSCRIBE_OK ||
                result.full_text_bytes > 8000) return 4;
            const auto size = static_cast<uint32_t>(result.full_text_bytes);
            if (fwrite(&size, sizeof(size), 1, stdout) != 1 ||
                (size && fwrite(result.full_text, 1, size, stdout) != size) ||
                fflush(stdout) != 0) return 5;
        } else {
            if (count > 480000) return 6;
            pcm.resize(count);
            if (fread(pcm.data(), sizeof(float), count, stdin) != count) return 7;
            if (transcribe_stream_feed(ptr, pcm.data(), count, nullptr) != TRANSCRIBE_OK) return 8;
        }
    }
}
