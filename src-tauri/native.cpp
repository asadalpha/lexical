#define NOMINMAX
#include <windows.h>
#include <whisper.h>
#include <ggml-backend.h>
#include <algorithm>
#include <cstring>
#include <memory>
#include <string>

struct Buffer {
    const unsigned char *data;
    size_t remaining;
};
static size_t read_model(void *ctx, void *out, size_t n) {
    auto &b = *static_cast<Buffer *>(ctx);
    n = std::min(n, b.remaining);
    memcpy(out, b.data, n);
    b.data += n;
    b.remaining -= n;
    return n;
}
static bool eof_model(void *ctx) { return static_cast<Buffer *>(ctx)->remaining == 0; }
static void close_model(void *) {}
static void quiet(enum ggml_log_level, const char *, void *) {}
static void init_logging() {
    static const bool initialized = (whisper_log_set(quiet, nullptr),true);
    (void)initialized;
}

static thread_local std::unique_ptr<whisper_vad_context,decltype(&whisper_vad_free)> detector(nullptr,whisper_vad_free);
extern "C" int speech_frames(const unsigned char *model, size_t size, const float *pcm, int n, bool reset, float *out) {
    if (!detector) {
        init_logging();
        Buffer buf{model, size};
        whisper_model_loader loader{&buf,read_model,eof_model,close_model};
        auto params = whisper_vad_default_context_params();
        params.use_gpu = false;
        params.n_threads = 1;
        detector.reset(whisper_vad_init_with_params(&loader,params));
    }
    if (!detector) return -1;
    if (reset) whisper_vad_reset_state(detector.get());
    if (!whisper_vad_detect_speech_no_reset(detector.get(),pcm,n)) return -1;
    int frames=whisper_vad_n_probs(detector.get());
    if (frames!=(n+511)/512) return -1;
    std::copy_n(whisper_vad_probs(detector.get()),frames,out);
    return frames;
}

// Use one ABI for every operation on a context, including destruction.
struct Runtime {
    decltype(&whisper_init_with_params) init=whisper_init_with_params;
    decltype(&whisper_free) release=whisper_free;
    decltype(&whisper_full) full=whisper_full;
    decltype(&whisper_full_n_segments) count=whisper_full_n_segments;
    decltype(&whisper_full_get_segment_text) segment=whisper_full_get_segment_text;
    bool gpu=false;
};
static Runtime load_runtime(const std::string &dir) {
    if (dir.empty()) return {};
    auto load=[&](const char *name){
        return LoadLibraryExA((dir+"\\"+name).c_str(),nullptr,LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR|LOAD_LIBRARY_SEARCH_SYSTEM32);
    };
    auto ggml=load("ggml.dll");
    auto dll=load("whisper.dll");
    if (!ggml || !dll) return {};
    auto backends=reinterpret_cast<decltype(&ggml_backend_load_all_from_path)>(GetProcAddress(ggml,"ggml_backend_load_all_from_path"));
    auto device=reinterpret_cast<decltype(&ggml_backend_dev_by_type)>(GetProcAddress(ggml,"ggml_backend_dev_by_type"));
    if (!backends || !device) return {};
    load("ggml-cuda.dll");
    backends(dir.c_str());
    if (!device(GGML_BACKEND_DEVICE_TYPE_GPU)) return {};
    Runtime api;
    #define LOAD(field, name) api.field=reinterpret_cast<decltype(api.field)>(GetProcAddress(dll,#name)); if(!api.field) return {}
    LOAD(init,whisper_init_with_params);
    LOAD(release,whisper_free);
    LOAD(full,whisper_full);
    LOAD(count,whisper_full_n_segments);
    LOAD(segment,whisper_full_get_segment_text);
    #undef LOAD
    auto log=reinterpret_cast<decltype(&whisper_log_set)>(GetProcAddress(dll,"whisper_log_set"));
    if (log) log(quiet,nullptr);
    api.gpu=true;
    return api;
}
static thread_local Runtime api;
static thread_local std::unique_ptr<whisper_context,decltype(&whisper_free)> ctx(nullptr,whisper_free);
extern "C" bool configure_gpu(const char *dir){
    static const Runtime optional=load_runtime(dir);
    if(!ctx) api=optional;
    return api.gpu;
}
extern "C" void warm_whisper(const unsigned char *model, size_t size) {
    if (!model) {ctx.reset(); return;}
    if (ctx) return;
    init_logging();
    Buffer buf{model,size};
    whisper_model_loader loader{&buf,read_model,eof_model,close_model};
    auto config = whisper_context_default_params();
    config.use_gpu = api.gpu;
    auto loaded=api.init(&loader,config);
    if (!loaded && api.gpu) {
        api=Runtime{};
        config.use_gpu=false;
        buf={model,size};
        loaded=api.init(&loader,config);
    }
    ctx=decltype(ctx)(loaded,api.release);
}
extern "C" int transcribe(const unsigned char *model, size_t size, const float *pcm, int n,
                          const char *prompt, char *out, size_t capacity,
                          ggml_abort_callback abort, void *data) {
    warm_whisper(model,size);
    if (!ctx) return -1;
    auto p = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    p.abort_callback=abort;
    p.abort_callback_user_data=data;
    p.n_threads = std::clamp<int>(GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) / 2, 1, 6);
    p.greedy.best_of = 1;
    p.language = "en";
    p.initial_prompt = prompt;
    p.no_context = true;
    p.no_timestamps = true;
    p.suppress_nst = true;
    p.temperature_inc = 0;
    p.print_progress = p.print_timestamps = p.print_realtime = false;
    if (api.full(ctx.get(), p, pcm, n) != 0) return -1;
    std::string text;
    for (int i=0; i<api.count(ctx.get()); ++i)
        text += api.segment(ctx.get(), i);
    if (text.size() >= capacity) return -1;
    memcpy(out, text.data(), text.size());
    return int(text.size());
}
