// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(all(windows, feature = "silero-te"))]
    {
        // libtorch often ships mkl_core without AVX512 dispatch DLLs; avoid fatal load on dev machines.
        std::env::set_var("MKL_DEBUG_CPU_TYPE", "5");
        std::env::set_var("KMP_DUPLICATE_LIB_OK", "TRUE");
    }
    #[cfg(feature = "local-llm")]
    if std::env::args().any(|arg| arg == veyro_lib::llm::LLM_SUBPROCESS_WORKER_ARG) {
        veyro_lib::llm::subprocess_worker::child_main();
    }
    #[cfg(feature = "local-llm")]
    veyro_lib::llm::engine::early_llama_vulkan_mitigation();
    veyro_lib::run()
}
