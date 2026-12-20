// Rust guideline compliant 2026-12-20
//! `module-cycle-growth` differential and absolute rule evaluation.

use std::collections::BTreeSet;

use crate::architecture::facts::ModuleRecord;
use crate::architecture::graph::{DeltaConfidence, DirectedGraph, GraphDiff, ModuleProjectionKind};
use crate::architecture::rules::{
    ArchSeverity, ArchitectureFinding, first_internal_edge, module_file_map, module_graph_props,
    select_witness_locations, stable_finding_fingerprint,
};
use crate::config::ModuleCycleGrowthRule;

/// Stable rule identifier for module cycle growth.
pub const RULE_MODULE_CYCLE_GROWTH: &str = "module-cycle-growth";

/// Evaluates `module-cycle-growth` differentially against a [`GraphDiff`].
pub(crate) fn evaluate_module_cycle_growth(
    diff: &GraphDiff,
    head_graph: &DirectedGraph,
    head_modules: &[ModuleRecord],
    projection: ModuleProjectionKind,
    rule: &ModuleCycleGrowthRule,
    max_witnesses: usize,
) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(rule.severity) else {
        return Vec::new();
    };

    let mod_file_map = module_file_map(head_modules);

    let mut findings = Vec::new();
    for delta in &diff.cyclic_deltas {
        let pair_breach = delta.new_mutual_pairs > rule.max_new_mutual_pairs;
        let edge_breach = delta.new_internal_edges.len() > rule.max_new_internal_edges;
        if !pair_breach && !edge_breach {
            continue;
        }

        let (primary_path, primary_line, related) = select_witness_locations(
            delta.new_internal_edges.first(),
            delta.witness.as_deref(),
            head_graph,
            |id| mod_file_map.get(id).map(|&f| (f.to_string(), 1)),
            "<module>",
            max_witnesses,
        );

        let members_joined = delta.members.join(", ");
        let witness_str = delta
            .witness
            .as_ref()
            .map(|w| w.join(" -> "))
            .unwrap_or_else(|| members_joined.clone());

        let mut props = module_graph_props(&diff.context.0, projection);
        props.insert("members".to_string(), members_joined.clone());
        props.insert("member_count".to_string(), delta.members.len().to_string());
        props.insert(
            "new_mutual_pairs".to_string(),
            delta.new_mutual_pairs.to_string(),
        );
        props.insert(
            "new_internal_edges".to_string(),
            delta.new_internal_edges.len().to_string(),
        );
        props.insert("witness".to_string(), witness_str.clone());

        let condition = if pair_breach {
            format!(
                "new mutual pairs: {} (limit {})",
                delta.new_mutual_pairs, rule.max_new_mutual_pairs
            )
        } else {
            format!(
                "new internal edges: {} (limit {})",
                delta.new_internal_edges.len(),
                rule.max_new_internal_edges
            )
        };
        let message = format!(
            "Module cycle regression in {{{members_joined}}}: {condition}; witness: {witness_str}"
        );

        let fingerprint = stable_finding_fingerprint(
            RULE_MODULE_CYCLE_GROWTH,
            &[
                &diff.context.0,
                &members_joined,
                if pair_breach { "pairs" } else { "edges" },
            ],
        );

        findings.push(ArchitectureFinding {
            rule_id: RULE_MODULE_CYCLE_GROWTH.to_string(),
            severity,
            path: primary_path,
            line: primary_line,
            fingerprint,
            message,
            confidence: delta.confidence,
            related_locations: related,
            properties: props,
        });
    }

    findings
}

/// Evaluates absolute `module-cycle-growth` audit findings (`scan` mode) on one graph.
pub(crate) fn scan_module_cycles(
    graph: &DirectedGraph,
    modules: &[ModuleRecord],
    projection: ModuleProjectionKind,
    rule: &ModuleCycleGrowthRule,
    max_witnesses: usize,
) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(rule.severity) else {
        return Vec::new();
    };

    let mod_file_map = module_file_map(modules);

    let mut findings = Vec::new();
    for comp in graph.strongly_connected_components() {
        if comp.len() < 2 {
            continue;
        }
        let comp_set: BTreeSet<String> = comp.iter().cloned().collect();
        let first_edge = first_internal_edge(&comp, &comp_set, graph);
        let witness = first_edge
            .as_ref()
            .and_then(|(u, v)| graph.shortest_cycle_witness(&comp_set, u, v));
        let (primary_path, primary_line, related) = select_witness_locations(
            first_edge.as_ref(),
            witness.as_deref(),
            graph,
            |id| mod_file_map.get(id).map(|&f| (f.to_string(), 1)),
            "<module>",
            max_witnesses,
        );

        let members_joined = comp.join(", ");
        let witness_str = witness
            .as_ref()
            .map(|w| w.join(" -> "))
            .unwrap_or_else(|| members_joined.clone());

        let mut props = module_graph_props(&graph.context.0, projection);
        props.insert("members".to_string(), members_joined.clone());
        props.insert("member_count".to_string(), comp.len().to_string());
        props.insert("witness".to_string(), witness_str.clone());

        let fingerprint = stable_finding_fingerprint(
            RULE_MODULE_CYCLE_GROWTH,
            &[&graph.context.0, &members_joined, "scan"],
        );

        findings.push(ArchitectureFinding {
            rule_id: RULE_MODULE_CYCLE_GROWTH.to_string(),
            severity,
            path: primary_path,
            line: primary_line,
            fingerprint,
            message: format!(
                "Cyclic module component {{{members_joined}}} ({} modules); witness: {witness_str}",
                comp.len()
            ),
            confidence: DeltaConfidence::Proven,
            related_locations: related,
            properties: props,
        });
    }
    findings
}
