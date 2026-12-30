// A single model serves length-prefixed requests over private binary pipes.
#define NOMINMAX
#include <windows.h>
#include "llama.h"
#include <iostream>
#include <vector>
#include <string>
#include <algorithm>
#include <fcntl.h>
#include <io.h>

#define LOAD(lib, fn) auto fn = reinterpret_cast<decltype(&::fn)>(GetProcAddress(lib, #fn)); if (!fn) return 2
int main() {
    _setmode(_fileno(stdin),_O_BINARY);
    _setmode(_fileno(stdout),_O_BINARY);
    auto ggml=LoadLibraryW(L"ggml.dll");
    auto dll=LoadLibraryW(L"llama.dll");
    if (!ggml || !dll) return 2;
    LOAD(ggml,ggml_backend_load_all);
    LOAD(dll,llama_model_default_params);
    LOAD(dll,llama_model_load_from_file);
    LOAD(dll,llama_model_get_vocab);
    LOAD(dll,llama_tokenize);
    LOAD(dll,llama_context_default_params);
    LOAD(dll,llama_init_from_model);
    LOAD(dll,llama_batch_get_one);
    LOAD(dll,llama_decode);
    LOAD(dll,llama_get_logits_ith);
    LOAD(dll,llama_vocab_n_tokens);
    LOAD(dll,llama_vocab_is_eog);
    LOAD(dll,llama_token_to_piece);
    LOAD(dll,llama_free);
    LOAD(dll,llama_get_memory);
    LOAD(dll,llama_memory_clear);
    LOAD(dll,llama_model_free);
    ggml_backend_load_all();
    auto options=llama_model_default_params();
    options.n_gpu_layers=0;
    auto model=llama_model_load_from_file("editor.gguf",options);
    if (!model) return 3;
    auto vocab=llama_model_get_vocab(model);
    std::vector<llama_token> tokens(1024);
    auto params=llama_context_default_params();
    params.n_ctx=1536;
    params.n_batch=1024;
    params.n_threads=params.n_threads_batch=4;
    auto ctx=llama_init_from_model(model,params);
    if (!ctx) return 5;
    // Touch the model before the first real utterance.
    llama_token warm=0;
    if (llama_decode(ctx,llama_batch_get_one(&warm,1))) return 6;
    uint32_t size=0;
    while (std::cin.read(reinterpret_cast<char*>(&size),4)) {
    if (!size || size>8192) return 1;
    std::string prompt(size,' ');
    if (!std::cin.read(prompt.data(),size)) return 1;
    int n=llama_tokenize(vocab,prompt.data(),int(prompt.size()),tokens.data(),1024,false,true);
    if (n<=0) return 4;
    llama_memory_clear(llama_get_memory(ctx),true);
    auto batch=llama_batch_get_one(tokens.data(),n);
    llama_token token=0;
    std::string result;
    for (int step=0;step<384;step++) {
        if (llama_decode(ctx,batch)) return 6;
        auto logits=llama_get_logits_ith(ctx,-1);
        if (!logits) return 6;
        token=int(std::max_element(logits,logits+llama_vocab_n_tokens(vocab))-logits);
        if (llama_vocab_is_eog(vocab,token)) {
            size=static_cast<uint32_t>(result.size());
            std::cout.write(reinterpret_cast<char*>(&size),4).write(result.data(),size).flush();
            break;
        }
        char piece[512];
        int length=llama_token_to_piece(vocab,token,piece,sizeof(piece),0,false);
        if (length<0 || result.size()+length>3500) return 7;
        result.append(piece,length);
        batch=llama_batch_get_one(&token,1);
    }
    if (!llama_vocab_is_eog(vocab,token)) return 8;
    }
    llama_free(ctx);
    llama_model_free(model);
    return 0;
}
