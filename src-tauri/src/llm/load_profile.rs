use crate::settings::LlmModelKind;

const LEGACY_MCP_N_CTX: u32 = 8192;
const LEGACY_REWRITE_N_CTX: u32 = 4096;
const LARGE_MCP_N_CTX: u32 = 32768;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LocalLlmLoadProfile {
    pub n_gpu_layers: u32,
    pub rewrite_n_ctx: u32,
    pub mcp_n_ctx: u32,
    /// When set, expert tensors for MoE blocks `0..n` stay on CPU (llama.cpp `--n-cpu-moe`).
    pub moe_cpu_layers: Option<u32>,
    /// Pure CPU llama path (disables Vulkan backend before init — avoids 0xc0000005 on MoE 20B).
    pub cpu_only_load: bool,
}

impl LocalLlmLoadProfile {
    pub fn session_n_ctx(self) -> u32 {
        self.rewrite_n_ctx.max(self.mcp_n_ctx)
    }
}

pub fn load_profile(kind: LlmModelKind, n_cpu_moe: u32) -> LocalLlmLoadProfile {
    match kind {
        LlmModelKind::Qwen36_35bA3b => LocalLlmLoadProfile {
            n_gpu_layers: 99,
            rewrite_n_ctx: LEGACY_REWRITE_N_CTX,
            mcp_n_ctx: LARGE_MCP_N_CTX,
            moe_cpu_layers: Some(n_cpu_moe.clamp(0, 128)),
            cpu_only_load: false,
        },
        LlmModelKind::GptOss20b => LocalLlmLoadProfile {
            n_gpu_layers: 0,
            rewrite_n_ctx: LEGACY_REWRITE_N_CTX,
            // 32K MCP KV on top of ~12 GB MoE weights often OOMs / crashes Vulkan; 8K fits agent steps.
            mcp_n_ctx: LEGACY_MCP_N_CTX,
            moe_cpu_layers: Some(n_cpu_moe.clamp(0, 128)),
            cpu_only_load: true,
        },
        LlmModelKind::Gemma4_12b => LocalLlmLoadProfile {
            n_gpu_layers: 99,
            rewrite_n_ctx: LEGACY_REWRITE_N_CTX,
            mcp_n_ctx: LARGE_MCP_N_CTX,
            moe_cpu_layers: None,
            cpu_only_load: false,
        },
        LlmModelKind::Gec08B => LocalLlmLoadProfile {
            n_gpu_layers: 1000,
            rewrite_n_ctx: 512,
            mcp_n_ctx: 512,
            moe_cpu_layers: None,
            cpu_only_load: false,
        },
        _ => LocalLlmLoadProfile {
            n_gpu_layers: 1000,
            rewrite_n_ctx: LEGACY_REWRITE_N_CTX,
            mcp_n_ctx: LEGACY_MCP_N_CTX,
            moe_cpu_layers: None,
            cpu_only_load: false,
        },
    }
}

/// Tensor name prefix patterns for `add_cpu_buft_override` (first N MoE blocks).
pub fn moe_cpu_layer_patterns(n_layers: u32) -> Vec<String> {
    (0..n_layers)
        .map(|layer| format!(r"blk\.{layer}\."))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qwen36_profile_uses_moe_layers_from_setting() {
        let profile = load_profile(LlmModelKind::Qwen36_35bA3b, 40);
        assert_eq!(profile.moe_cpu_layers, Some(40));
        assert_eq!(profile.mcp_n_ctx, 32768);
    }

    #[test]
    fn gpt_oss_profile_uses_moe_layers_from_setting() {
        let profile = load_profile(LlmModelKind::GptOss20b, 24);
        assert_eq!(profile.moe_cpu_layers, Some(24));
        assert_eq!(profile.mcp_n_ctx, LEGACY_MCP_N_CTX);
    }

    #[test]
    fn moe_patterns_match_first_n_blocks() {
        let patterns = moe_cpu_layer_patterns(2);
        assert_eq!(patterns, vec![r"blk\.0\.", r"blk\.1\."]);
    }

    #[test]
    fn session_n_ctx_is_max_of_rewrite_and_mcp() {
        let profile = load_profile(LlmModelKind::Gemma4_12b, 40);
        assert_eq!(profile.session_n_ctx(), 32768);
    }
}
