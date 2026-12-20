// Rust guideline compliant 2026-12-20
//! `tangle-growth` rule and unique structural-mass join (Section 8.3, M19–M20).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::api::SnapshotIndex;
use crate::architecture::facts::{DeclarationId, DeclarationKind, DeclarationRecord, ModuleRecord};
use crate::architecture::graph::{DeltaConfidence, DirectedGraph, GraphDiff};
use crate::architecture::rules::{
    ArchSeverity, ArchitectureFinding, EvidenceLocation, stable_finding_fingerprint,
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

/// Evaluates `tangle-growth` differentially against a declaration-group [`GraphDiff`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_tangle_growth(
    diff: &GraphDiff,
    base_graph: &DirectedGraph,
    head_graph: &DirectedGraph,
    base_declarations: &[DeclarationRecord],
    head_declarations: &[DeclarationRecord],
    base_decl_mass: &BTreeMap<DeclarationId, f64>,
    head_decl_mass: &BTreeMap<DeclarationId, f64>,
    base_mass_cov: &MassJoinCoverage,
    head_mass_cov: &MassJoinCoverage,
    _head_modules: &[ModuleRecord],
    most_in_mind: usize,
    rule: &TangleGrowthRule,
    max_witnesses: usize,
) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(rule.severity) else {
        return Vec::new();
    };

    let head_decl_map: BTreeMap<&str, &DeclarationRecord> = head_declarations
        .iter()
        .map(|d| (d.id.0.as_str(), d))
        .collect();

    let (base_t, base_e) = compute_tangled_mass(
        base_graph,
        base_declarations,
        base_decl_mass,
        base_mass_cov.total_joined_mass,
        most_in_mind,
    );
    let (head_t, head_e) = compute_tangled_mass(
        head_graph,
        head_declarations,
        head_decl_mass,
        head_mass_cov.total_joined_mass,
        most_in_mind,
    );

    let mut findings = Vec::new();
    for delta in &diff.cyclic_deltas {
        if !is_qualifying_tangle(&delta.members, &head_decl_map, most_in_mind) {
            continue;
        }
        let pair_breach = delta.new_mutual_pairs > rule.max_new_mutual_pairs;
        let edge_breach = !delta.new_internal_edges.is_empty();
        if !pair_breach && !edge_breach {
            continue;
        }

        let distinct_mods: BTreeSet<&str> = delta
            .members
            .iter()
            .filter_map(|m| head_decl_map.get(m.as_str()).map(|d| d.module.0.as_str()))
            .collect();

        let (primary_path, primary_line, related) = select_tangle_locations(
            delta.new_internal_edges.first(),
            delta.witness.as_deref(),
            head_graph,
            &head_decl_map,
            max_witnesses,
        );

        let members_joined = delta.members.join(", ");
        let witness_str = delta
            .witness
            .as_ref()
            .map(|w| w.join(" -> "))
            .unwrap_or_else(|| members_joined.clone());

        let mut props = BTreeMap::new();
        props.insert("context".to_string(), diff.context.0.clone());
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
            head_mass_cov.unjoined_declarations.to_string(),
        );
        props.insert("witness".to_string(), witness_str.clone());

        let fingerprint =
            stable_finding_fingerprint(RULE_TANGLE_GROWTH, &[&diff.context.0, &members_joined]);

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
        (head_t - base_t) / base_t > rule.mass_growth_limit
    } else {
        head_t > 0.0 && findings.is_empty()
    };
    if mass_grew_significantly && findings.is_empty() {
        let mut props = BTreeMap::new();
        props.insert("context".to_string(), diff.context.0.clone());
        props.insert("base_tangled_mass".to_string(), format!("{base_t:.2}"));
        props.insert("head_tangled_mass".to_string(), format!("{head_t:.2}"));
        props.insert("base_tangled_ratio".to_string(), format!("{base_e:.4}"));
        props.insert("head_tangled_ratio".to_string(), format!("{head_e:.4}"));
        props.insert(
            "mass_join_unjoined".to_string(),
            head_mass_cov.unjoined_declarations.to_string(),
        );
        findings.push(ArchitectureFinding {
            rule_id: RULE_TANGLE_GROWTH.to_string(),
            severity,
            path: "<repository>".to_string(),
            line: 1,
            fingerprint: stable_finding_fingerprint(
                RULE_TANGLE_GROWTH,
                &[&diff.context.0, "aggregate-mass"],
            ),
            message: format!(
                "Absolute tangled function mass grew from {base_t:.2} to {head_t:.2} (ratio {base_e:.4} -> {head_e:.4}, limit +{:.1}%)",
                rule.mass_growth_limit * 100.0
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
        let first_edge = comp.iter().find_map(|u| {
            graph.adjacency.get(u).and_then(|targets| {
                targets
                    .keys()
                    .find(|v| comp_set.contains(*v))
                    .map(|v| (u.clone(), v.clone()))
            })
        });
        let witness = first_edge
            .as_ref()
            .and_then(|(u, v)| graph.shortest_cycle_witness(&comp_set, u, v));
        let (primary_path, primary_line, related) = select_tangle_locations(
            first_edge.as_ref(),
            witness.as_deref(),
            graph,
            &decl_map,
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

fn select_tangle_locations(
    primary_edge: Option<&(String, String)>,
    witness: Option<&[String]>,
    graph: &DirectedGraph,
    decl_map: &BTreeMap<&str, &DeclarationRecord>,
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
        } else if let Some(decl) = decl_map.get(u.as_str()) {
            primary_path = decl.definition.path.clone();
            primary_line = decl.definition.start_line as usize;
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
        primary_path = "<declaration>".to_string();
    }
    (primary_path, primary_line, related)
}
