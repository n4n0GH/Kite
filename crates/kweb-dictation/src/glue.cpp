// What kweb wants of the engine that its C interface doesn't have.

#include "ggml.h"
#include "ggml_graph.hpp"

// What the engine's files would have run before `main`: build.rs, `closed`.
using Begin = void (*)();
extern "C" __attribute__((visibility("hidden"))) Begin kweb_dictation_first[], kweb_dictation_last[];

// Once, before anything else: with how many threads it works, and that it says nothing on the
// standard error by itself but what is wrong.
extern "C" void kweb_dictation_prepare(int threads) {
    for (Begin * begin = kweb_dictation_first; begin < kweb_dictation_last; ++begin) {
        (*begin)();
    }
    ggml_log_set(
        [](ggml_log_level level, const char * text, void *) {
            if (level == GGML_LOG_LEVEL_ERROR) {
                fputs(text, stderr);
            }
        },
        nullptr);
    pk::set_num_threads(threads);
}

extern "C" void kweb_dictation_threads(int threads) {
    pk::set_num_threads(threads);
}
