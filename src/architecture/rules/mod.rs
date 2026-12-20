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
use crate::architecture::facts::{Digest, ModuleRecord};
use crate::architecture::graph::{DeltaConfidence, DirectedGraph, ModuleProjectionKind};
use crate::config::{GateConfig, RuleSeverity};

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

/// Maps each module ID to its primary source file path for finding locations.
pub(crate) fn module_file_map(modules: &[ModuleRecord]) -> BTreeMap<&str, &str> {
    modules
        .iter()
        .filter_map(|m| {
            m.source_files
                .first()
                .map(|f| (m.id.0.as_str(), f.as_str()))
        })
        .collect()
}

/// Builds the common `context` and `projection` property map for module-graph findings.
pub(crate) fn module_graph_props(
    context: &str,
    projection: ModuleProjectionKind,
) -> BTreeMap<String, String> {
    let mut props = BTreeMap::new();
    props.insert("context".to_string(), context.to_string());
    props.insert(
        "projection".to_string(),
        match projection {
            ModuleProjectionKind::Knowledge => "knowledge".to_string(),
            ModuleProjectionKind::Runtime => "runtime".to_string(),
        },
    );
    props
}

/// Filters suppressed findings and sorts deterministically by `(rule_id, path, line, fingerprint)`.
pub(crate) fn finalize_findings(
    mut findings: Vec<ArchitectureFinding>,
    cfg: &GateConfig,
) -> Vec<ArchitectureFinding> {
    findings.retain(|f| !cfg.is_suppressed(&f.rule_id, &f.path, f.line));
    findings.sort_by(|a, b| {
        (&a.rule_id, &a.path, a.line, &a.fingerprint).cmp(&(
            &b.rule_id,
            &b.path,
            b.line,
            &b.fingerprint,
        ))
    });
    findings
}

/// Returns the lexicographically smallest directed edge inside `comp_set`, if any.
pub(crate) fn first_internal_edge(
    comp: &[String],
    comp_set: &std::collections::BTreeSet<String>,
    graph: &DirectedGraph,
) -> Option<(String, String)> {
    comp.iter().find_map(|u| {
        graph.adjacency.get(u).and_then(|targets| {
            targets
                .keys()
                .find(|v| comp_set.contains(*v))
                .map(|v| (u.clone(), v.clone()))
        })
    })
}

/// Selects primary location and bounded witness `related_locations` for a cycle or tangle finding.
pub(crate) fn select_witness_locations(
    primary_edge: Option<&(String, String)>,
    witness: Option<&[String]>,
    graph: &DirectedGraph,
    fallback_loc: impl Fn(&str) -> Option<(String, usize)>,
    default_path: &str,
    max_witnesses: usize,
) -> (String, usize, Vec<EvidenceLocation>) {
    let mut primary_path = String::new();
    let mut primary_line = 1usize;

    if let Some((u, v)) = primary_edge {
        if let Some(site) = graph
            .adjacency
            .get(u)
            .and_then(|t| t.get(v))
            .and_then(|sites| sites.first())
        {
            primary_path = site.path.clone();
            primary_line = site.start_line as usize;
        } else if let Some((path, line)) = fallback_loc(u) {
            primary_path = path;
            primary_line = line;
        }
    }

    let mut related = Vec::new();
    if let Some(path) = witness {
        for pair in path.windows(2) {
            if related.len() >= max_witnesses {
                break;
            }
            let (u, v) = (&pair[0], &pair[1]);
            if let Some(site) = graph
                .adjacency
                .get(u)
                .and_then(|t| t.get(v))
                .and_then(|sites| sites.first())
            {
                if primary_path.is_empty() {
                    primary_path = site.path.clone();
                    primary_line = site.start_line as usize;
                } else if site.path != primary_path || site.start_line as usize != primary_line {
                    related.push(EvidenceLocation {
                        path: site.path.clone(),
                        line: site.start_line as usize,
                        label: format!("{u} -> {v}"),
                    });
                }
            }
        }
    }

    if primary_path.is_empty() {
        primary_path = default_path.to_string();
    }
    (primary_path, primary_line, related)
}
