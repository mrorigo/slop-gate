// Rust guideline compliant 2026-09-12
//! Repository-owned gate policy and suppression configuration.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::path::is_relative_path;

/// The only supported configuration schema version.
const CONFIG_VERSION: u32 = 1;

/// Validated repository policy for gate rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GateConfig {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) exclude: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) architecture: Option<ArchitectureConfig>,
    #[serde(default)]
    pub(crate) rules: Rules,
    #[serde(default)]
    suppressions: Vec<Suppression>,
}

/// Global settings for semantic architecture rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ArchitectureConfig {
    #[serde(default)]
    pub(crate) projection: ArchitectureProjection,
    #[serde(default = "default_true")]
    pub(crate) exclude_tests: bool,
    #[serde(default = "default_true")]
    pub(crate) exclude_generated: bool,
    #[serde(default = "default_most_in_mind")]
    pub(crate) most_in_mind: usize,
    #[serde(default)]
    pub(crate) incomplete_warning: IncompleteWarningMode,
}

impl Default for ArchitectureConfig {
    fn default() -> Self {
        Self {
            projection: ArchitectureProjection::Knowledge,
            exclude_tests: true,
            exclude_generated: true,
            most_in_mind: default_most_in_mind(),
            incomplete_warning: IncompleteWarningMode::Report,
        }
    }
}

/// Module graph projection mode in policy configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ArchitectureProjection {
    #[default]
    Knowledge,
    Runtime,
}

/// Policy behavior when a warning-only architecture rule has incomplete coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IncompleteWarningMode {
    #[default]
    Report,
    Fail,
}

/// Per-rule thresholds and severities.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rules {
    #[serde(default)]
    pub(crate) function_mass: FunctionMassRule,
    #[serde(default)]
    pub(crate) near_clone: NearCloneRule,
    #[serde(default)]
    pub(crate) lint_suppression: LintSuppressionRule,
    #[serde(default)]
    pub(crate) unsafe_surface: UnsafeSurfaceRule,
    #[serde(default)]
    pub(crate) dependency_surface: DependencySurfaceRule,
    #[serde(default)]
    pub(crate) structural_erosion: StructuralErosionRule,
    #[serde(default, skip_serializing_if = "ModuleCycleGrowthRule::is_default")]
    pub(crate) module_cycle_growth: ModuleCycleGrowthRule,
    #[serde(default, skip_serializing_if = "ModuleCouplingGrowthRule::is_default")]
    pub(crate) module_coupling_growth: ModuleCouplingGrowthRule,
    #[serde(default, skip_serializing_if = "TangleGrowthRule::is_default")]
    pub(crate) tangle_growth: TangleGrowthRule,
    #[serde(default, skip_serializing_if = "ModuleDepthErosionRule::is_default")]
    pub(crate) module_depth_erosion: ModuleDepthErosionRule,
    #[serde(default, skip_serializing_if = "EncapsulationErosionRule::is_default")]
    pub(crate) encapsulation_erosion: EncapsulationErosionRule,
    #[serde(default, skip_serializing_if = "WideDirectoryRule::is_default")]
    pub(crate) wide_directory: WideDirectoryRule,
    #[serde(default, skip_serializing_if = "LongFileRule::is_default")]
    pub(crate) long_file: LongFileRule,
}

/// Module cycle growth rule policy (defaults OFF).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModuleCycleGrowthRule {
    #[serde(default = "default_off")]
    pub(crate) severity: RuleSeverity,
    #[serde(default)]
    pub(crate) max_new_mutual_pairs: u64,
    #[serde(default)]
    pub(crate) max_new_internal_edges: usize,
}

impl Default for ModuleCycleGrowthRule {
    fn default() -> Self {
        Self {
            severity: RuleSeverity::Off,
            max_new_mutual_pairs: 0,
            max_new_internal_edges: 0,
        }
    }
}

impl ModuleCycleGrowthRule {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Module coupling growth rule policy (defaults OFF).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModuleCouplingGrowthRule {
    #[serde(default = "default_off")]
    pub(crate) severity: RuleSeverity,
    #[serde(default = "default_max_new_edges_per_module")]
    pub(crate) max_new_edges_per_module: usize,
    #[serde(default = "default_max_outgoing")]
    pub(crate) max_outgoing: usize,
    #[serde(default)]
    pub(crate) report_fan_in: bool,
}

impl Default for ModuleCouplingGrowthRule {
    fn default() -> Self {
        Self {
            severity: RuleSeverity::Off,
            max_new_edges_per_module: default_max_new_edges_per_module(),
            max_outgoing: default_max_outgoing(),
            report_fan_in: false,
        }
    }
}

impl ModuleCouplingGrowthRule {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Declaration tangle growth rule policy (defaults OFF).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TangleGrowthRule {
    #[serde(default = "default_off")]
    pub(crate) severity: RuleSeverity,
    #[serde(default)]
    pub(crate) max_new_mutual_pairs: u64,
    #[serde(default = "default_mass_growth_limit")]
    pub(crate) mass_growth_limit: f64,
    #[serde(default = "default_erosion_delta_limit")]
    pub(crate) ratio_growth_limit: f64,
}

impl Default for TangleGrowthRule {
    fn default() -> Self {
        Self {
            severity: RuleSeverity::Off,
            max_new_mutual_pairs: 0,
            mass_growth_limit: default_mass_growth_limit(),
            ratio_growth_limit: default_erosion_delta_limit(),
        }
    }
}

impl TangleGrowthRule {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Module depth erosion rule policy (defaults OFF).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModuleDepthErosionRule {
    #[serde(default = "default_off")]
    pub(crate) severity: RuleSeverity,
    #[serde(default = "default_max_interface_growth")]
    pub(crate) max_interface_growth: f64,
    #[serde(default = "default_min_new_operations")]
    pub(crate) min_new_operations: usize,
    #[serde(default = "default_max_depth_decline")]
    pub(crate) max_depth_decline: f64,
}

impl Default for ModuleDepthErosionRule {
    fn default() -> Self {
        Self {
            severity: RuleSeverity::Off,
            max_interface_growth: default_max_interface_growth(),
            min_new_operations: default_min_new_operations(),
            max_depth_decline: default_max_depth_decline(),
        }
    }
}

impl ModuleDepthErosionRule {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Encapsulation erosion rule policy (defaults OFF).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EncapsulationErosionRule {
    #[serde(default = "default_off")]
    pub(crate) severity: RuleSeverity,
    #[serde(default)]
    pub(crate) max_new_external_writers: usize,
    #[serde(default)]
    pub(crate) max_new_reach_relationships: usize,
    #[serde(default)]
    pub(crate) tangle_insider_compat: bool,
}

impl Default for EncapsulationErosionRule {
    fn default() -> Self {
        Self {
            severity: RuleSeverity::Off,
            max_new_external_writers: 0,
            max_new_reach_relationships: 0,
            tangle_insider_compat: false,
        }
    }
}

impl EncapsulationErosionRule {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Wide directory physical layout rule policy (defaults OFF).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WideDirectoryRule {
    #[serde(default = "default_off")]
    pub(crate) severity: RuleSeverity,
    #[serde(default = "default_max_children")]
    pub(crate) max_children: usize,
}

impl Default for WideDirectoryRule {
    fn default() -> Self {
        Self {
            severity: RuleSeverity::Off,
            max_children: default_max_children(),
        }
    }
}

impl WideDirectoryRule {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Long file physical layout rule policy (defaults OFF).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LongFileRule {
    #[serde(default = "default_off")]
    pub(crate) severity: RuleSeverity,
    #[serde(default = "default_max_lines")]
    pub(crate) max_lines: usize,
}

impl Default for LongFileRule {
    fn default() -> Self {
        Self {
            severity: RuleSeverity::Off,
            max_lines: default_max_lines(),
        }
    }
}

impl LongFileRule {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Lint-suppression growth policy.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LintSuppressionRule {
    /// Severity assigned to newly introduced or broadened suppressions.
    #[serde(default)]
    pub(crate) severity: RuleSeverity,
}

/// Unsafe-surface growth policy.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UnsafeSurfaceRule {
    /// Severity assigned to newly introduced unsafe constructs.
    #[serde(default)]
    pub(crate) severity: RuleSeverity,
}

/// Dependency-surface growth policy.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DependencySurfaceRule {
    /// Severity assigned to new or expanded dependency edges.
    #[serde(default)]
    pub(crate) severity: RuleSeverity,
}

/// Function-mass rule policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FunctionMassRule {
    #[serde(default)]
    pub(crate) severity: RuleSeverity,
    #[serde(default = "default_new_mass_limit")]
    pub(crate) new_function_limit: f64,
    #[serde(default = "default_delta_limit")]
    pub(crate) delta_limit: f64,
}

/// Near-clone rule policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NearCloneRule {
    #[serde(default)]
    pub(crate) severity: RuleSeverity,
    #[serde(default = "default_minimum_sloc")]
    pub(crate) minimum_sloc: usize,
    #[serde(default = "default_minimum_tokens")]
    pub(crate) minimum_tokens: usize,
    #[serde(default = "default_similarity_threshold")]
    pub(crate) similarity_threshold: f64,
    #[serde(default = "default_max_candidates")]
    pub(crate) max_candidates: usize,
    /// Whether duplicated statement blocks inside large functions are reported.
    #[serde(default = "default_true")]
    pub(crate) detect_blocks: bool,
    /// Candidate budget for block detection, independent of `max_candidates`.
    ///
    /// Block detection compares every shingle window of a function, so it needs
    /// a wider budget than whole-function comparison to preserve recall.
    #[serde(default = "default_block_max_candidates")]
    pub(crate) block_max_candidates: usize,
    /// Maximum duplicated blocks reported per function.
    #[serde(default = "default_block_max_families")]
    pub(crate) block_max_families: usize,
    /// Minimum tokens in a duplicated block, defaulting to three times
    /// `minimum_tokens`.
    ///
    /// Block detection exists for duplication that whole-function comparison
    /// cannot see, which is duplication substantial enough to be worth
    /// extracting. Small repeated idioms are already covered by the
    /// whole-function floor and are not block findings.
    #[serde(default)]
    pub(crate) block_minimum_tokens: Option<usize>,
}

/// Structural erosion policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StructuralErosionRule {
    #[serde(default)]
    pub(crate) severity: RuleSeverity,
    #[serde(default = "default_erosion_limit")]
    pub(crate) erosion_limit: f64,
    #[serde(default = "default_erosion_delta_limit")]
    pub(crate) delta_limit: f64,
    /// Limit on growth of absolute high-complexity mass between base and head.
    #[serde(default = "default_mass_growth_limit")]
    pub(crate) mass_growth_limit: f64,
    #[serde(default = "default_complexity_cutoff")]
    pub(crate) complexity_cutoff: u32,
    #[serde(default = "default_top_contributors")]
    pub(crate) top_contributors: usize,
}

/// Whether a rule is disabled, advisory, or merge-blocking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RuleSeverity {
    Off,
    #[default]
    Warn,
    Error,
}

/// A justified exact-location exception to a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Suppression {
    rule: String,
    path: String,
    line: Option<usize>,
    reason: String,
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            exclude: Vec::new(),
            architecture: None,
            rules: Rules::default(),
            suppressions: Vec::new(),
        }
    }
}

impl Default for FunctionMassRule {
    fn default() -> Self {
        Self {
            severity: RuleSeverity::Warn,
            new_function_limit: default_new_mass_limit(),
            delta_limit: default_delta_limit(),
        }
    }
}

impl Default for NearCloneRule {
    fn default() -> Self {
        Self {
            severity: RuleSeverity::Warn,
            minimum_sloc: default_minimum_sloc(),
            minimum_tokens: default_minimum_tokens(),
            similarity_threshold: default_similarity_threshold(),
            max_candidates: default_max_candidates(),
            detect_blocks: default_true(),
            block_max_candidates: default_block_max_candidates(),
            block_max_families: default_block_max_families(),
            block_minimum_tokens: None,
        }
    }
}

macro_rules! structural_erosion_defaults {
    () => {
        StructuralErosionRule {
            severity: RuleSeverity::Warn,
            erosion_limit: default_erosion_limit(),
            delta_limit: default_erosion_delta_limit(),
            mass_growth_limit: default_mass_growth_limit(),
            complexity_cutoff: default_complexity_cutoff(),
            top_contributors: default_top_contributors(),
        }
    };
}

impl Default for StructuralErosionRule {
    fn default() -> Self {
        structural_erosion_defaults!()
    }
}

impl NearCloneRule {
    /// Returns the minimum tokens a duplicated block must span.
    ///
    /// # Returns
    ///
    /// Returns the configured override, or three times `minimum_tokens`.
    pub(crate) fn block_minimum_tokens(&self) -> Option<usize> {
        self.block_minimum_tokens
            .or_else(|| self.minimum_tokens.checked_mul(3))
    }
}

impl GateConfig {
    /// Loads `.slop-gate.toml` from the repository root, or warning defaults.
    pub(crate) fn load(root: &Path) -> Result<Self> {
        let path = root.join(".slop-gate.toml");
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(&path).map_err(|source| Error::Io {
            operation: "read configuration",
            path: path.clone(),
            source,
        })?;
        Self::from_toml(&raw).map_err(|error| {
            Error::invalid("configuration file", format!("{}: {error}", path.display()))
        })
    }

    /// Parses and validates one TOML configuration document.
    pub(crate) fn from_toml(raw: &str) -> Result<Self> {
        let config =
            toml::from_str::<Self>(raw).map_err(|error| Error::invalid("configuration", error))?;
        config.validate()?;
        Ok(config)
    }

    /// Returns whether `path` is excluded by the repository policy's `exclude` list.
    pub(crate) fn is_excluded(&self, path: &str) -> bool {
        self.exclude.iter().any(|entry| {
            let prefix = entry.trim_end_matches('/');
            path == prefix
                || (path.starts_with(prefix) && path.as_bytes().get(prefix.len()) == Some(&b'/'))
        })
    }

    /// Returns whether a finding is suppressed by an exact configured exception.
    pub(crate) fn is_suppressed(&self, rule: &str, path: &str, line: usize) -> bool {
        self.suppressions.iter().any(|suppression| {
            suppression.rule == rule
                && suppression.path == path
                && suppression.line.is_none_or(|value| value == line)
        })
    }

    /// Returns a stable policy fingerprint for artifact compatibility checks.
    pub(crate) fn fingerprint(&self) -> Result<String> {
        let encoded = serde_json::to_vec(self)
            .map_err(|error| Error::invalid("configuration serialization", error))?;
        Ok(blake3::hash(&encoded).to_hex().to_string())
    }

    /// Returns effective architecture settings (explicit or defaults).
    pub(crate) fn architecture_settings(&self) -> ArchitectureConfig {
        self.architecture.clone().unwrap_or_default()
    }

    /// Returns whether any semantic or physical layout architecture rule is enabled.
    pub(crate) fn has_any_architecture_rule(&self) -> bool {
        self.has_any_semantic_rule()
            || self.rules.wide_directory.severity != RuleSeverity::Off
            || self.rules.long_file.severity != RuleSeverity::Off
    }

    /// Returns whether any semantic-provider-backed architecture rule is enabled.
    pub(crate) fn has_any_semantic_rule(&self) -> bool {
        self.rules.module_cycle_growth.severity != RuleSeverity::Off
            || self.rules.module_coupling_growth.severity != RuleSeverity::Off
            || self.rules.tangle_growth.severity != RuleSeverity::Off
            || self.rules.module_depth_erosion.severity != RuleSeverity::Off
            || self.rules.encapsulation_erosion.severity != RuleSeverity::Off
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.version != CONFIG_VERSION {
            return Err(Error::invalid(
                "configuration version",
                format!("{}; expected {}", self.version, CONFIG_VERSION),
            ));
        }
        validate_function_mass(&self.rules.function_mass)?;
        validate_near_clone(&self.rules.near_clone)?;
        validate_structural_erosion(&self.rules.structural_erosion)?;
        validate_architecture_config(self)?;
        validate_excludes(&self.exclude)?;
        validate_suppressions(&self.suppressions)
    }
}

/// Validates function-mass limits.
///
/// # Arguments
///
/// * `rule` - Function-mass policy.
///
/// # Returns
///
/// Returns an error when a limit is negative or not finite.
fn validate_function_mass(rule: &FunctionMassRule) -> Result<()> {
    if !rule.new_function_limit.is_finite()
        || rule.new_function_limit < 0.0
        || !rule.delta_limit.is_finite()
        || rule.delta_limit < 0.0
    {
        return Err(Error::invalid(
            "function-mass limits",
            "must be finite non-negative numbers",
        ));
    }
    Ok(())
}

/// Validates near-clone thresholds.
///
/// # Arguments
///
/// * `rule` - Near-clone policy.
///
/// # Returns
///
/// Returns an error when a threshold is unusable. `minimum_tokens` must exceed
/// one shingle window, or block detection cannot express a run length.
fn validate_near_clone(rule: &NearCloneRule) -> Result<()> {
    if !(0.0..=1.0).contains(&rule.similarity_threshold)
        || rule.minimum_sloc == 0
        || rule.minimum_tokens <= crate::analysis::SHINGLE_SIZE
        || rule.max_candidates == 0
        || rule.block_max_candidates == 0
        || rule.block_max_families == 0
        || rule.block_minimum_tokens().is_none()
    {
        return Err(Error::invalid(
            "near-clone thresholds",
            "must be positive, similarity must be within 0.0..=1.0, and minimum_tokens must exceed one shingle window",
        ));
    }
    Ok(())
}

/// Validates structural-erosion limits.
///
/// # Arguments
///
/// * `rule` - Structural-erosion policy.
///
/// # Returns
///
/// Returns an error when a limit is out of range.
fn validate_structural_erosion(rule: &StructuralErosionRule) -> Result<()> {
    if !rule.erosion_limit.is_finite()
        || !(0.0..=1.0).contains(&rule.erosion_limit)
        || !rule.delta_limit.is_finite()
        || rule.delta_limit < 0.0
        || !rule.mass_growth_limit.is_finite()
        || rule.mass_growth_limit < 0.0
        || rule.top_contributors == 0
        || rule.top_contributors > 10
    {
        return Err(Error::invalid(
            "structural-erosion thresholds",
            "limits must be finite, erosion_limit must be within 0.0..=1.0, and top_contributors must be within 1..=10",
        ));
    }
    Ok(())
}

fn validate_architecture_config(config: &GateConfig) -> Result<()> {
    if let Some(arch) = &config.architecture
        && arch.most_in_mind == 0
    {
        return Err(Error::invalid(
            "architecture.most_in_mind",
            "must be at least 1",
        ));
    }
    let tangle = &config.rules.tangle_growth;
    if !tangle.mass_growth_limit.is_finite()
        || tangle.mass_growth_limit < 0.0
        || !tangle.ratio_growth_limit.is_finite()
        || !(0.0..=1.0).contains(&tangle.ratio_growth_limit)
    {
        return Err(Error::invalid(
            "tangle-growth thresholds",
            "mass_growth_limit must be finite non-negative and ratio_growth_limit within 0.0..=1.0",
        ));
    }
    let depth = &config.rules.module_depth_erosion;
    if !depth.max_interface_growth.is_finite()
        || depth.max_interface_growth < 0.0
        || !depth.max_depth_decline.is_finite()
        || !(0.0..=1.0).contains(&depth.max_depth_decline)
    {
        return Err(Error::invalid(
            "module-depth-erosion thresholds",
            "max_interface_growth must be finite non-negative and max_depth_decline within 0.0..=1.0",
        ));
    }
    if config.rules.wide_directory.max_children == 0 {
        return Err(Error::invalid(
            "wide-directory.max_children",
            "must be at least 1",
        ));
    }
    if config.rules.long_file.max_lines == 0 {
        return Err(Error::invalid("long-file.max_lines", "must be at least 1"));
    }
    Ok(())
}

/// Validates configured repository-relative exclude paths.
fn validate_excludes(excludes: &[String]) -> Result<()> {
    for entry in excludes {
        let trimmed = entry.trim_end_matches('/');
        if trimmed.is_empty() || entry.contains('\\') || !is_relative_path(trimmed) {
            return Err(Error::invalid(
                "exclude path",
                format!("must be a non-empty repository-relative path: {entry:?}"),
            ));
        }
    }
    Ok(())
}

/// Validates configured suppressions.
///
/// # Arguments
///
/// * `suppressions` - Declared exceptions.
///
/// # Returns
///
/// Returns an error when a suppression names an unsupported rule, an absolute
/// path, a zero line, or no reason.
fn validate_suppressions(suppressions: &[Suppression]) -> Result<()> {
    for suppression in suppressions {
        if !matches!(
            suppression.rule.as_str(),
            "function-mass"
                | "near-clone"
                | "lint-suppression-growth"
                | "unsafe-surface-growth"
                | "dependency-surface-growth"
                | "structural-erosion"
                | "module-cycle-growth"
                | "module-coupling-growth"
                | "tangle-growth"
                | "module-depth-erosion"
                | "encapsulation-erosion"
                | "wide-directory"
                | "long-file"
        ) || !is_relative_path(&suppression.path)
            || suppression.reason.trim().is_empty()
            || suppression.line == Some(0)
        {
            return Err(Error::invalid(
                "suppression",
                "requires a supported rule, relative path, positive optional line, and reason",
            ));
        }
    }
    Ok(())
}

fn default_off() -> RuleSeverity {
    RuleSeverity::Off
}
fn default_most_in_mind() -> usize {
    7
}
fn default_max_new_edges_per_module() -> usize {
    3
}
fn default_max_outgoing() -> usize {
    12
}
fn default_max_interface_growth() -> f64 {
    0.20
}
fn default_min_new_operations() -> usize {
    2
}
fn default_max_depth_decline() -> f64 {
    0.15
}
fn default_max_children() -> usize {
    15
}
fn default_max_lines() -> usize {
    2000
}

fn default_version() -> u32 {
    CONFIG_VERSION
}
fn default_new_mass_limit() -> f64 {
    80.0
}
fn default_delta_limit() -> f64 {
    20.0
}
fn default_minimum_sloc() -> usize {
    8
}
fn default_minimum_tokens() -> usize {
    40
}
fn default_similarity_threshold() -> f64 {
    0.85
}
fn default_max_candidates() -> usize {
    64
}
fn default_block_max_candidates() -> usize {
    256
}
fn default_block_max_families() -> usize {
    3
}
fn default_true() -> bool {
    true
}
fn default_erosion_limit() -> f64 {
    0.50
}
fn default_erosion_delta_limit() -> f64 {
    0.08
}
fn default_mass_growth_limit() -> f64 {
    0.08
}
fn default_complexity_cutoff() -> u32 {
    10
}
fn default_top_contributors() -> usize {
    3
}

#[cfg(test)]
mod tests {
    use super::{GateConfig, RuleSeverity};

    #[test]
    fn defaults_are_warning_only() {
        let config = GateConfig::default();
        assert_eq!(config.rules.function_mass.severity, RuleSeverity::Warn);
        assert_eq!(config.rules.near_clone.severity, RuleSeverity::Warn);
        assert_eq!(config.rules.lint_suppression.severity, RuleSeverity::Warn);
        assert_eq!(config.rules.structural_erosion.erosion_limit, 0.50);
        assert_eq!(config.rules.structural_erosion.delta_limit, 0.08);
        assert_eq!(config.rules.structural_erosion.mass_growth_limit, 0.08);
        assert!(config.rules.near_clone.detect_blocks);
        assert_eq!(config.rules.near_clone.block_max_candidates, 256);
        assert_eq!(config.rules.near_clone.block_max_families, 3);
        assert_eq!(config.rules.structural_erosion.complexity_cutoff, 10);
        assert_eq!(config.rules.structural_erosion.top_contributors, 3);
    }

    #[test]
    fn rejects_invalid_structural_erosion_limits() {
        assert!(
            GateConfig::from_toml("[rules.structural_erosion]\nerosion_limit = 1.1\n").is_err()
        );
        assert!(
            GateConfig::from_toml("[rules.structural_erosion]\ntop_contributors = 0\n").is_err()
        );
    }

    #[test]
    fn rejects_unknown_configuration_keys() {
        let config = toml::from_str::<GateConfig>("unknown = true");
        assert!(config.is_err());
    }

    #[test]
    fn exclude_validates_paths_matches_boundaries_and_preserves_empty_fingerprint() {
        let config = GateConfig::from_toml(
            r#"
version = 1
exclude = ["tests/fixtures/bad/", "src/broken.rs"]
"#,
        )
        .unwrap();
        assert!(config.is_excluded("tests/fixtures/bad/a.rs"));
        assert!(config.is_excluded("tests/fixtures/bad"));
        assert!(config.is_excluded("src/broken.rs"));
        assert!(!config.is_excluded("tests/fixtures/bad_other/a.rs"));
        assert!(!config.is_excluded("src/lib.rs"));

        assert!(GateConfig::from_toml("exclude = [\"../escape.rs\"]").is_err());
        assert!(GateConfig::from_toml("exclude = [\"/abs/path.rs\"]").is_err());
        assert!(GateConfig::from_toml("exclude = [\"\"]").is_err());

        let empty = GateConfig::from_toml("version = 1\n").unwrap();
        assert_eq!(
            empty.fingerprint().unwrap(),
            GateConfig::default().fingerprint().unwrap()
        );
    }
}
