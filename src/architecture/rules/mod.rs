// Rust guideline compliant 2026-12-20
//! Architectural regression and audit rules.

pub mod coupling;
pub mod cycles;
pub mod depth;
pub mod encapsulation;
pub mod layout;
pub mod tangles;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::api::ApiFinding;
use crate::architecture::facts::Digest;
use crate::architecture::graph::DeltaConfidence;
use crate::config::RuleSeverity;

/// Severity of an architectural finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchSeverity {
    /// Advisory warning.
    Warning,
    /// Merge-blocking error.
    Error,
}

impl ArchSeverity {
    /// Converts a configured [`RuleSeverity`] into an active [`ArchSeverity`], or `None` if `Off`.
    pub(crate) fn from_rule_severity(sev: RuleSeverity) -> Option<Self> {
        match sev {
            RuleSeverity::Off => None,
            RuleSeverity::Warn => Some(Self::Warning),
            RuleSeverity::Error => Some(Self::Error),
        }
    }

    /// Returns the lowercase string name (`"warning"` or `"error"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// One repository-relative evidence location attached to an [`ArchitectureFinding`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EvidenceLocation {
    /// Repository-relative POSIX path.
    pub path: String,
    /// One-based line number.
    pub line: usize,
    /// Short explanation of this site's role in the architectural finding.
    pub label: String,
}

/// Typed architectural finding produced by differential (`check`) or absolute (`scan`) evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureFinding {
    /// Stable hyphen-separated rule identifier (e.g. `module-cycle-growth`).
    pub rule_id: String,
    /// Active severity from trusted policy.
    pub severity: ArchSeverity,
    /// Primary repository-relative path.
    pub path: String,
    /// Primary one-based line number.
    pub line: usize,
    /// Stable line-independent fingerprint for deduplication and suppression tracking.
    pub fingerprint: String,
    /// Human-readable summary message.
    pub message: String,
    /// Confidence of the finding (`Proven` vs `Observational`).
    pub confidence: DeltaConfidence,
    /// Additional causal or witness locations (for human display and SARIF `relatedLocations`).
    pub related_locations: Vec<EvidenceLocation>,
    /// Structured rule-specific metrics and metadata.
    pub properties: BTreeMap<String, String>,
}

impl ArchitectureFinding {
    /// Converts this finding into the stable [`ApiFinding`] representation.
    pub fn to_api_finding(&self) -> ApiFinding {
        let first_related = self.related_locations.first();
        let mut props = self.properties.clone();
        props.insert(
            "confidence".to_string(),
            match self.confidence {
                DeltaConfidence::Proven => "proven".to_string(),
                DeltaConfidence::Observational => "observational".to_string(),
            },
        );
        ApiFinding {
            rule_id: self.rule_id.clone(),
            severity: self.severity.as_str().to_string(),
            path: self.path.clone(),
            line: self.line,
            related_path: first_related.map(|l| l.path.clone()),
            related_line: first_related.map(|l| l.line),
            fingerprint: self.fingerprint.clone(),
            message: self.message.clone(),
            properties: props,
        }
    }
}

/// Computes a deterministic, line-independent finding fingerprint.
pub(crate) fn stable_finding_fingerprint(rule_id: &str, parts: &[&str]) -> String {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"slop-gate-arch-finding-v1\0");
    buf.extend_from_slice(rule_id.as_bytes());
    for part in parts {
        buf.push(0);
        buf.extend_from_slice(part.as_bytes());
    }
    Digest::of_bytes(&buf).0
}
