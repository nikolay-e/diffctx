use std::sync::LazyLock;

pub struct AnalyticsConfig {
    pub hotspot_degree_weight: f64,
}

impl Default for AnalyticsConfig {
    fn default() -> Self {
        Self {
            hotspot_degree_weight: 0.5,
        }
    }
}

pub static ANALYTICS: LazyLock<AnalyticsConfig> = LazyLock::new(AnalyticsConfig::default);
