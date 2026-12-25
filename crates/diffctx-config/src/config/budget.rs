use std::sync::LazyLock;

pub struct BudgetConfig {
    pub unlimited: u32,
    pub auto_multiplier: f64,
    pub auto_min: u32,
    pub auto_max: u32,
    /// Per-core-fragment ceiling when sizing the auto budget. A core fragment
    /// that is a whole-file `Chunk` (e.g. a 2000-line unparsed template touched
    /// by one hunk) would otherwise inflate the budget by its entire byte
    /// weight, dragging in the whole repo as "context". Capping each core
    /// fragment's budget contribution decouples "how big are the files I edited"
    /// from "how much of the repo do I pull in". Does not affect whether the
    /// changed file is included (it always is) — only the context budget it earns.
    pub core_token_cap_per_fragment: u32,
    /// Markdown scaffolding around one listed path (`- ` + backticks + newline).
    pub envelope_overhead_per_entry: u32,
    /// The summary's fixed part: title and section headers.
    pub envelope_overhead: u32,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            unlimited: 10_000_000,
            auto_multiplier: 3.0,
            auto_min: 8_000,
            auto_max: 48_000,
            core_token_cap_per_fragment: 1_500,
            envelope_overhead_per_entry: 4,
            envelope_overhead: 24,
        }
    }
}

pub static BUDGET: LazyLock<BudgetConfig> = LazyLock::new(BudgetConfig::default);
