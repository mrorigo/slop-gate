// Rust guideline compliant 2026-12-20
//! `tangle-growth` rule and unique structural-mass join (Section 8.3, M19–M20).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::api::SnapshotIndex;
use crate::architecture::facts::{DeclarationId, DeclarationKind, DeclarationRecord};
use crate::architecture::graph::{DeltaConfidence, DirectedGraph, GraphDiff};
use crate::architecture::rules::{
    ArchSeverity, ArchitectureFinding, first_internal_edge, select_witness_locations,
    stable_finding_fingerprint,
};
use crate::config::TangleGrowthRule;

/// Stable rule identifier for declaration tangle growth.
pub const RULE_TANGLE_GROWTH: &str = "tangle-growth";

/// Disclosed coverage of joining semantic function/method declarations to structural [`crate::analysis::FunctionRecord`] mass.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MassJoinCoverage {
    /// Number of semantic callable declarations eligible for structural mass join.
    pub eligible_declarations: usize,
    /// Number of eligible declarations matched to a structural [`crate::analysis::FunctionRecord`].
    pub joined_declarations: usize,
    /// Number of eligible declarations with no structural match (mass never fabricated).
    pub unjoined_declarations: usize,
    /// Sum of `FunctionRecord.mass` across all unique joined declarations.
    pub total_joined_mass: f64,
}

/// Joins semantic callable declarations to structural [`crate::analysis::FunctionRecord`] mass.
///
/// Never invents or estimates mass for unjoined declarations; reports exact join coverage
/// in [`MassJoinCoverage`] (M20).
pub fn join_structural_mass(
    declarations: &[DeclarationRecord],
    structural: &SnapshotIndex,
) -> (BTreeMap<DeclarationId, f64>, MassJoinCoverage) {
    let mut by_file: BTreeMap<&str, Vec<&crate::analysis::FunctionRecord>> = BTreeMap::new();
    for file in &structural.files {
        by_file
            .entry(file.path.as_str())
            .or_default()
            .extend(file.functions.iter());
    }

    let mut decl_mass: BTreeMap<DeclarationId, f64> = BTreeMap::new();
    let mut eligible = 0usize;
    let mut joined = 0usize;
    let mut unjoined = 0usize;
    let mut total_mass = 0.0f64;

    for decl in declarations {
        if !matches!(
            decl.kind,
            DeclarationKind::Function
                | DeclarationKind::Method
                | DeclarationKind::Constructor
                | DeclarationKind::Accessor
        ) {
            continue;
        }
        eligible += 1;
        let line = decl.definition.start_line as usize;
        let matched = by_file
            .get(decl.definition.path.as_str())
            .and_then(|funcs| {
                // Prefer exact start_line + name match, then tightest enclosing line span with matching name.
                funcs
                    .iter()
                    .find(|f| f.start_line == line && f.name == decl.name)
                    .or_else(|| {
                        funcs
                            .iter()
                            .filter(|f| {
                                f.start_line <= line && line <= f.end_line && f.name == decl.name
                            })
                            .min_by_key(|f| f.end_line.saturating_sub(f.start_line))
                    })
                    .or_else(|| funcs.iter().find(|f| f.start_line == line))
            });

        if let Some(func) = matched {
            decl_mass.insert(decl.id.clone(), func.mass);
            joined += 1;
            total_mass += func.mass;
        } else {
            unjoined += 1;
        }
    }

    (
        decl_mass,
        MassJoinCoverage {
            eligible_declarations: eligible,
            joined_declarations: joined,
            unjoined_declarations: unjoined,
            total_joined_mass: total_mass,
        },
    )
}

/// Computes unique tangled function mass `T` and ratio `E = T / total_eligible_mass`
/// across all qualifying declaration tangles.
///
/// Each joined function is summed at most once even if grouped under an owner with multiple
/// references.
pub fn compute_tangled_mass(
    graph: &DirectedGraph,
    declarations: &[DeclarationRecord],
    decl_mass: &BTreeMap<DeclarationId, f64>,
    total_eligible_mass: f64,
    most_in_mind: usize,
) -> (f64, f64) {
    let decl_map: BTreeMap<&str, &DeclarationRecord> =
        declarations.iter().map(|d| (d.id.0.as_str(), d)).collect();

    let mut tangled_owners: BTreeSet<&str> = BTreeSet::new();
    for comp in graph.strongly_connected_components() {
        if is_qualifying_tangle(&comp, &decl_map, most_in_mind) {
            for member in comp {
                if let Some((&k, _)) = decl_map.get_key_value(member.as_str()) {
                    tangled_owners.insert(k);
                }
            }
        }
    }

    // Sum each unique joined declaration belonging to any tangled owner/group once.
    let mut summed_decls: BTreeSet<&DeclarationId> = BTreeSet::new();
    let mut tangled_mass = 0.0f64;
    for decl in declarations {
        let group = top_owner_id(&decl.id, &decl_map);
        if tangled_owners.contains(group.0.as_str())
            && summed_decls.insert(&decl.id)
            && let Some(&mass) = decl_mass.get(&decl.id)
        {
            tangled_mass += mass;
        }
    }

    let ratio = if total_eligible_mass > 0.0 {
        tangled_mass / total_eligible_mass
    } else {
        0.0
    };
    (tangled_mass, ratio)
}

/// Bundled inputs for differential [`evaluate_tangle_growth`] evaluation.
pub(crate) struct TangleEvalContext<'a> {
    pub(crate) diff: &'a GraphDiff,
    pub(crate) base_graph: &'a DirectedGraph,
    pub(crate) head_graph: &'a DirectedGraph,
    pub(crate) base_declarations: &'a [DeclarationRecord],
    pub(crate) head_declarations: &'a [DeclarationRecord],
    pub(crate) base_decl_mass: &'a BTreeMap<DeclarationId, f64>,
    pub(crate) head_decl_mass: &'a BTreeMap<DeclarationId, f64>,
    pub(crate) base_mass_cov: &'a MassJoinCoverage,
    pub(crate) head_mass_cov: &'a MassJoinCoverage,
    pub(crate) most_in_mind: usize,
    pub(crate) rule: &'a TangleGrowthRule,
    pub(crate) max_witnesses: usize,
}

/// Evaluates `tangle-growth` differentially against a declaration-group [`GraphDiff`].
pub(crate) fn evaluate_tangle_growth(ctx: &TangleEvalContext<'_>) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(ctx.rule.severity) else {
        return Vec::new();
    };

    let head_decl_map: BTreeMap<&str, &DeclarationRecord> = ctx
        .head_declarations
        .iter()
        .map(|d| (d.id.0.as_str(), d))
        .collect();

    let (base_t, base_e) = compute_tangled_mass(
        ctx.base_graph,
        ctx.base_declarations,
        ctx.base_decl_mass,
        ctx.base_mass_cov.total_joined_mass,
        ctx.most_in_mind,
    );
    let (head_t, head_e) = compute_tangled_mass(
        ctx.head_graph,
        ctx.head_declarations,
        ctx.head_decl_mass,
        ctx.head_mass_cov.total_joined_mass,
        ctx.most_in_mind,
    );

    let mut findings = Vec::new();
    for delta in &ctx.diff.cyclic_deltas {
        if !is_qualifying_tangle(&delta.members, &head_decl_map, ctx.most_in_mind) {
            continue;
        }
        let pair_breach = delta.new_mutual_pairs > ctx.rule.max_new_mutual_pairs;
        let edge_breach = !delta.new_internal_edges.is_empty();
        if !pair_breach && !edge_breach {
            continue;
        }

        let distinct_mods: BTreeSet<&str> = delta
            .members
            .iter()
            .filter_map(|m| head_decl_map.get(m.as_str()).map(|d| d.module.0.as_str()))
            .collect();

        let (primary_path, primary_line, related) = select_witness_locations(
            delta.new_internal_edges.first(),
            delta.witness.as_deref(),
            ctx.head_graph,
            |id| {
                head_decl_map
                    .get(id)
                    .map(|d| (d.definition.path.clone(), d.definition.start_line as usize))
            },
            "<declaration>",
            ctx.max_witnesses,
        );

        let members_joined = delta.members.join(", ");
        let witness_str = delta
            .witness
            .as_ref()
            .map(|w| w.join(" -> "))
            .unwrap_or_else(|| members_joined.clone());

        let mut props = BTreeMap::new();
        props.insert("context".to_string(), ctx.diff.context.0.clone());
        props.insert("members".to_string(), members_joined.clone());
        props.insert("member_count".to_string(), delta.members.len().to_string());
        props.insert("module_span".to_string(), distinct_mods.len().to_string());
        props.insert(
            "new_mutual_pairs".to_string(),
            delta.new_mutual_pairs.to_string(),
        );
        props.insert("base_tangled_mass".to_string(), format!("{base_t:.2}"));
        props.insert("head_tangled_mass".to_string(), format!("{head_t:.2}"));
        props.insert("base_tangled_ratio".to_string(), format!("{base_e:.4}"));
        props.insert("head_tangled_ratio".to_string(), format!("{head_e:.4}"));
        props.insert(
            "mass_join_unjoined".to_string(),
            ctx.head_mass_cov.unjoined_declarations.to_string(),
        );
        props.insert("witness".to_string(), witness_str.clone());

        let fingerprint =
            stable_finding_fingerprint(RULE_TANGLE_GROWTH, &[&ctx.diff.context.0, &members_joined]);

        findings.push(ArchitectureFinding {
            rule_id: RULE_TANGLE_GROWTH.to_string(),
            severity,
            path: primary_path,
            line: primary_line,
            fingerprint,
            message: format!(
                "Declaration tangle regression across {} module(s) ({} declarations, new mutual pairs: {}): {}; tangled mass {:.2} -> {:.2}",
                distinct_mods.len(),
                delta.members.len(),
                delta.new_mutual_pairs,
                witness_str,
                base_t,
                head_t
            ),
            confidence: delta.confidence,
            related_locations: related,
            properties: props,
        });
    }

    // Also report aggregate absolute tangled-mass growth even if ratio dropped (M19).
    let mass_grew_significantly = if base_t > 0.0 {
        (head_t - base_t) / base_t > ctx.rule.mass_growth_limit
    } else {
        head_t > 0.0 && findings.is_empty()
    };
    if mass_grew_significantly && findings.is_empty() {
        let mut props = BTreeMap::new();
        props.insert("context".to_string(), ctx.diff.context.0.clone());
        props.insert("base_tangled_mass".to_string(), format!("{base_t:.2}"));
        props.insert("head_tangled_mass".to_string(), format!("{head_t:.2}"));
        props.insert("base_tangled_ratio".to_string(), format!("{base_e:.4}"));
        props.insert("head_tangled_ratio".to_string(), format!("{head_e:.4}"));
        props.insert(
            "mass_join_unjoined".to_string(),
            ctx.head_mass_cov.unjoined_declarations.to_string(),
        );
        findings.push(ArchitectureFinding {
            rule_id: RULE_TANGLE_GROWTH.to_string(),
            severity,
            path: "<repository>".to_string(),
            line: 1,
            fingerprint: stable_finding_fingerprint(
                RULE_TANGLE_GROWTH,
                &[&ctx.diff.context.0, "aggregate-mass"],
            ),
            message: format!(
                "Absolute tangled function mass grew from {base_t:.2} to {head_t:.2} (ratio {base_e:.4} -> {head_e:.4}, limit +{:.1}%)",
                ctx.rule.mass_growth_limit * 100.0
            ),
            confidence: DeltaConfidence::Proven,
            related_locations: Vec::new(),
            properties: props,
        });
    }

    findings
}

/// Evaluates absolute `tangle-growth` audit findings (`scan` mode).
pub(crate) fn scan_tangles(
    graph: &DirectedGraph,
    declarations: &[DeclarationRecord],
    most_in_mind: usize,
    rule: &TangleGrowthRule,
    max_witnesses: usize,
) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(rule.severity) else {
        return Vec::new();
    };
    let decl_map: BTreeMap<&str, &DeclarationRecord> =
        declarations.iter().map(|d| (d.id.0.as_str(), d)).collect();

    let mut findings = Vec::new();
    for comp in graph.strongly_connected_components() {
        if !is_qualifying_tangle(&comp, &decl_map, most_in_mind) {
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
            |id| {
                decl_map
                    .get(id)
                    .map(|d| (d.definition.path.clone(), d.definition.start_line as usize))
            },
            "<declaration>",
            max_witnesses,
        );
        let members_joined = comp.join(", ");
        let mut props = BTreeMap::new();
        props.insert("context".to_string(), graph.context.0.clone());
        props.insert("members".to_string(), members_joined.clone());
        props.insert("member_count".to_string(), comp.len().to_string());

        findings.push(ArchitectureFinding {
            rule_id: RULE_TANGLE_GROWTH.to_string(),
            severity,
            path: primary_path,
            line: primary_line,
            fingerprint: stable_finding_fingerprint(
                RULE_TANGLE_GROWTH,
                &[&graph.context.0, &members_joined, "scan"],
            ),
            message: format!(
                "Declaration tangle of {} declarations: {}",
                comp.len(),
                members_joined
            ),
            confidence: DeltaConfidence::Proven,
            related_locations: related,
            properties: props,
        });
    }
    findings
}

fn is_qualifying_tangle(
    comp: &[String],
    decl_map: &BTreeMap<&str, &DeclarationRecord>,
    most_in_mind: usize,
) -> bool {
    if comp.len() < 2 {
        return false;
    }
    if comp.len() > most_in_mind {
        return true;
    }
    let distinct_mods: BTreeSet<&str> = comp
        .iter()
        .filter_map(|m| decl_map.get(m.as_str()).map(|d| d.module.0.as_str()))
        .collect();
    distinct_mods.len() >= 2
}

fn top_owner_id<'a>(
    id: &'a DeclarationId,
    decl_map: &BTreeMap<&'a str, &'a DeclarationRecord>,
) -> &'a DeclarationId {
    let mut current = id;
    while let Some(rec) = decl_map.get(current.0.as_str()) {
        if let Some(owner) = &rec.owner
            && decl_map.contains_key(owner.0.as_str())
        {
            current = owner;
            continue;
        }
        break;
    }
    current
}
