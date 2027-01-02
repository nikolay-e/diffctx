use crate::config::limits::PPR;
use crate::config::mode::mode as mode_config;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoringMode {
    Ppr,
    Ego,
    Bm25,
    Rrf,
    Pit,
}

impl ScoringMode {
    pub fn from_str(s: &str) -> Result<Self, String> {
        let named = SCORING_MODES
            .iter()
            .find(|(name, _)| s.eq_ignore_ascii_case(name));
        named.map(|(_, mode)| *mode).ok_or_else(|| {
            format!(
                "unknown scoring_mode '{s}': expected one of {}",
                SCORING_MODE_NAMES.join("|")
            )
        })
    }
}

const SCORING_MODES: [(&str, ScoringMode); 5] = [
    ("ppr", ScoringMode::Ppr),
    ("ego", ScoringMode::Ego),
    ("bm25", ScoringMode::Bm25),
    ("rrf", ScoringMode::Rrf),
    ("pit", ScoringMode::Pit),
];

/// What `--scoring` accepts, read off the table that parses it: a copy of the
/// list once left `pit` reachable through the engine and refused by the CLI.
pub const SCORING_MODE_NAMES: &[&str] = &{
    let mut names = [""; SCORING_MODES.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = SCORING_MODES[i].0;
        i += 1;
    }
    names
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectiveMode {
    Submodular,
    BoltzmannModular,
}

impl ObjectiveMode {
    pub fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "boltzmann" | "boltzmann_modular" | "modular_boltzmann" => Self::BoltzmannModular,
            _ => Self::Submodular,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PipelineConfig {
    pub scoring: ScoringMode,
    pub objective: ObjectiveMode,
    pub bm25_top_k: usize,
    pub ego_depth: usize,
    pub ppr_alpha: f64,
}

impl PipelineConfig {
    pub fn from_mode(mode: ScoringMode) -> Self {
        let m = mode_config();
        // The fusion modes (rrf/pit) deliberately share EGO's universe and
        // depth: the fusion gain must come from ranking the same universe
        // better, not from a wider candidate supply that would confound it
        // with a discovery change.
        let (bm25_top_k, ego_depth) = match mode {
            ScoringMode::Ppr => (m.bm25_top_k_primary, m.ego_depth_default),
            ScoringMode::Ego | ScoringMode::Rrf | ScoringMode::Pit => {
                (m.bm25_top_k_primary, m.ego_depth_extended)
            }
            ScoringMode::Bm25 => (m.bm25_top_k_off, m.ego_depth_default),
        };
        // The objective override is part of the mode resolution so every
        // caller of the heavy phase — the product and the corpus harness —
        // runs the same objective; it used to be applied in the product
        // pipeline alone, one more way for the harness to measure a system
        // nobody runs (#149, #232).
        let objective = std::env::var("DIFFCTX_OBJECTIVE")
            .map_or(ObjectiveMode::Submodular, |s| ObjectiveMode::from_str(&s));
        Self {
            scoring: mode,
            objective,
            bm25_top_k,
            ego_depth,
            ppr_alpha: PPR.alpha,
        }
    }
}
