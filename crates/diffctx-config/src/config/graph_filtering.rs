use std::sync::LazyLock;

pub struct GraphFilteringConfig {
    pub hub_out_degree_threshold: usize,
    pub min_lines_for_signature: u32,
    pub max_cache_bytes: usize,
}

impl Default for GraphFilteringConfig {
    fn default() -> Self {
        Self {
            hub_out_degree_threshold: 3,
            min_lines_for_signature: 5,
            max_cache_bytes: 200 * 1024 * 1024,
        }
    }
}

pub static GRAPH_FILTERING: LazyLock<GraphFilteringConfig> =
    LazyLock::new(GraphFilteringConfig::default);
