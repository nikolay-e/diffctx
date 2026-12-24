use std::sync::LazyLock;

pub struct RenderConfig {
    pub section_symbol_max_chars: usize,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            section_symbol_max_chars: 50,
        }
    }
}

pub static RENDER: LazyLock<RenderConfig> = LazyLock::new(RenderConfig::default);
