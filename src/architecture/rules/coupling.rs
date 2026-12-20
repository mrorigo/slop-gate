// Rust guideline compliant 2026-12-20
//! `module-coupling-growth` differential and absolute rule evaluation.

use std::collections::BTreeMap;

use crate::architecture::facts::ModuleRecord;
use crate::architecture::graph::{DeltaConfidence, DirectedGraph, GraphDiff, ModuleProjectionKind};
use crate::architecture::rules::{
    ArchSeverity, ArchitectureFinding, EvidenceLocation, stable_finding_fingerprint,
};
use crate::config::ModuleCouplingGrowthRule;

/// Stable rule identifier for module coupling growth.
pub const RULE_MODULE_COUPLING_GROWTH: &str = "module-coupling-growth";

/// Evaluates `module-coupling-growth` differentially against a [`GraphDiff`].
///
/// Triggers when a module adds more than `rule.max_new_edges_per_module` distinct new
/// outgoing internal dependencies, regardless of whether old edges were removed (M01, M02).
pub(crate) fn evaluate_module_coupling_growth(
    diff: &GraphDiff,
    head_graph: &DirectedGraph,
    head_modules: &[ModuleRecord],
    projection: ModuleProjectionKind,
    rule: &ModuleCouplingGrowthRule,
    max_witnesses: usize,
) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(rule.severity) else {
        return Vec::new();
    };

    let mod_file_map: BTreeMap<&str, &str> = head_modules
        .iter()
        .filter_map(|m| {
            m.source_files
                .first()
                .map(|f| (m.id.0.as_str(), f.as_str()))
        })
        .collect();

    let mut findings = Vec::new();
    for delta in &diff.coupling_deltas {
        if delta.added_outgoing.len() <= rule.max_new_edges_per_module {
            continue;
        }

        let mut primary_path = mod_file_map
            .get(delta.vertex.as_str())
            .copied()
            .unwrap_or("<module>")
            .to_string();
        let mut primary_line = 1usize;
        let mut related = Vec::new();

        for target in &delta.added_outgoing {
            if let Some(site) = head_graph
                .adjacency
                .get(&delta.vertex)
                .and_then(|t| t.get(target))
                .and_then(|sites| sites.first())
            {
                if primary_line == 1 && related.is_empty() {
                    primary_path = site.path.clone();
                    primary_line = site.start_line as usize;
                } else if related.len() < max_witnesses {
                    related.push(EvidenceLocation {
                        path: site.path.clone(),
                        line: site.start_line as usize,
                        label: format!("{} -> {target}", delta.vertex),
                    });
                }
            }
        }

        let added_joined = delta.added_outgoing.join(", ");
        let mut props = BTreeMap::new();
        props.insert("context".to_string(), diff.context.0.clone());
        props.insert(
            "projection".to_string(),
            match projection {
                ModuleProjectionKind::Knowledge => "knowledge".to_string(),
                ModuleProjectionKind::Runtime => "runtime".to_string(),
            },
        );
        props.insert("module".to_string(), delta.vertex.clone());
        props.insert("base_outgoing".to_string(), delta.base_outgoing.to_string());
        props.insert("head_outgoing".to_string(), delta.head_outgoing.to_string());
        props.insert(
            "added_outgoing_count".to_string(),
            delta.added_outgoing.len().to_string(),
        );
        props.insert("added_outgoing".to_string(), added_joined.clone());
        props.insert(
            "max_new_edges_per_module".to_string(),
            rule.max_new_edges_per_module.to_string(),
        );

        let fingerprint = stable_finding_fingerprint(
            RULE_MODULE_COUPLING_GROWTH,
            &[&diff.context.0, &delta.vertex],
        );

        findings.push(ArchitectureFinding {
            rule_id: RULE_MODULE_COUPLING_GROWTH.to_string(),
            severity,
            path: primary_path,
            line: primary_line,
            fingerprint,
            message: format!(
                "Module {} added {} new outgoing dependencies (limit {}): {} (fan-out {} -> {})",
                delta.vertex,
                delta.added_outgoing.len(),
                rule.max_new_edges_per_module,
                added_joined,
                delta.base_outgoing,
                delta.head_outgoing,
            ),
            confidence: DeltaConfidence::Proven,
            related_locations: related,
            properties: props,
        });
    }

    findings
}

/// Evaluates absolute `module-coupling-growth` audit findings (`scan` mode) on one graph.
pub(crate) fn scan_module_coupling(
    graph: &DirectedGraph,
    modules: &[ModuleRecord],
    projection: ModuleProjectionKind,
    rule: &ModuleCouplingGrowthRule,
) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(rule.severity) else {
        return Vec::new();
    };
    let mod_file_map: BTreeMap<&str, &str> = modules
        .iter()
        .filter_map(|m| {
            m.source_files
                .first()
                .map(|f| (m.id.0.as_str(), f.as_str()))
        })
        .collect();

    let mut findings = Vec::new();
    for (vertex, targets) in &graph.adjacency {
        if targets.len() <= rule.max_outgoing {
            continue;
        }
        let path = mod_file_map
            .get(vertex.as_str())
            .copied()
            .unwrap_or("<module>")
            .to_string();
        let mut props = BTreeMap::new();
        props.insert("context".to_string(), graph.context.0.clone());
        props.insert(
            "projection".to_string(),
            match projection {
                ModuleProjectionKind::Knowledge => "knowledge".to_string(),
                ModuleProjectionKind::Runtime => "runtime".to_string(),
            },
        );
        props.insert("module".to_string(), vertex.clone());
        props.insert("outgoing".to_string(), targets.len().to_string());
        props.insert("max_outgoing".to_string(), rule.max_outgoing.to_string());

        let fingerprint = stable_finding_fingerprint(
            RULE_MODULE_COUPLING_GROWTH,
            &[&graph.context.0, vertex, "scan"],
        );

        findings.push(ArchitectureFinding {
            rule_id: RULE_MODULE_COUPLING_GROWTH.to_string(),
            severity,
            path,
            line: 1,
            fingerprint,
            message: format!(
                "Module {vertex} has {} outgoing internal dependencies (limit {})",
                targets.len(),
                rule.max_outgoing
            ),
            confidence: DeltaConfidence::Proven,
            related_locations: Vec::new(),
            properties: props,
        });
    }
    findings
}
