// Rust guideline compliant 2026-12-20
//! `module-depth-erosion` differential and absolute rule evaluation (Section 8.4, M03–M08).

use std::collections::{BTreeMap, BTreeSet};

use crate::architecture::facts::{
    DeclarationId, DeclarationKind, DeclarationRecord, ModuleId, ModuleRecord, ReferenceRecord,
    ReferenceTarget,
};
use crate::architecture::graph::DeltaConfidence;
use crate::architecture::rules::{ArchSeverity, ArchitectureFinding, stable_finding_fingerprint};
use crate::config::ModuleDepthErosionRule;

/// Stable rule identifier for module depth erosion.
pub const RULE_MODULE_DEPTH_EROSION: &str = "module-depth-erosion";

/// Computed interface/depth metrics for one logical module.
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleDepthMetrics {
    /// Logical module identifier.
    pub module: ModuleId,
    /// Primary source file for reporting.
    pub primary_file: String,
    /// Number of distinct externally consumed underlying operations (`W`).
    pub shown: usize,
    /// Number of non-wrapper operations with no external consumers (`H`).
    pub hidden: usize,
    /// Number of declarations explicitly marked exported (tracked separately from `W`).
    pub declared_exported: usize,
    /// Number of distinct owners exposing at least one shown operation.
    pub shown_owners: usize,
    /// Maximum number of shown operations on any single owner.
    pub max_owner_width: usize,
    /// Whether this module satisfies the shallow-module predicate.
    pub is_shallow: bool,
    /// Optional structural mass depth `D = M_h / (1 + W)` when mass join is available.
    pub mass_depth: Option<f64>,
}

/// Computes per-module interface/depth metrics, attributing forwarding wrappers to their
/// underlying target operation (M07).
pub fn compute_module_depth_metrics(
    modules: &[ModuleRecord],
    declarations: &[DeclarationRecord],
    references: &[ReferenceRecord],
    decl_mass: &BTreeMap<DeclarationId, f64>,
    most_in_mind: usize,
    exclude_tests: bool,
    exclude_generated: bool,
) -> BTreeMap<ModuleId, ModuleDepthMetrics> {
    let active_mods: BTreeMap<&ModuleId, &ModuleRecord> = modules
        .iter()
        .filter(|m| (!exclude_tests || !m.is_test) && (!exclude_generated || !m.is_generated))
        .map(|m| (&m.id, m))
        .collect();

    let decl_map: BTreeMap<&DeclarationId, &DeclarationRecord> = declarations
        .iter()
        .filter(|d| active_mods.contains_key(&d.module))
        .map(|d| (&d.id, d))
        .collect();

    // Collect operations consumed from outside their own module, resolving forwarding wrappers.
    let mut externally_used: BTreeSet<DeclarationId> = BTreeSet::new();
    for reference in references {
        let ReferenceTarget::Internal(raw_target) = &reference.target else {
            continue;
        };
        let (Some(from_decl), Some(target_decl)) =
            (decl_map.get(&reference.from), decl_map.get(raw_target))
        else {
            continue;
        };
        if from_decl.module == target_decl.module {
            continue;
        }
        let resolved_target = resolve_forwarding_target(&target_decl.id, &decl_map);
        if let Some(resolved_decl) = decl_map.get(resolved_target)
            && is_depth_operation(resolved_decl.kind)
        {
            externally_used.insert(resolved_decl.id.clone());
        }
    }

    let mut result = BTreeMap::new();
    for (&mod_id, mod_rec) in &active_mods {
        let mut shown_ops: BTreeSet<&DeclarationId> = BTreeSet::new();
        let mut hidden_ops: BTreeSet<&DeclarationId> = BTreeSet::new();
        let mut owner_shown_counts: BTreeMap<&DeclarationId, usize> = BTreeMap::new();
        let mut declared_exported = 0usize;
        let mut hidden_mass = 0.0f64;
        let mut all_hidden_joined = true;

        for decl in declarations.iter().filter(|d| &d.module == mod_id) {
            if !is_depth_operation(decl.kind) {
                continue;
            }
            if decl.exported == Some(true) {
                declared_exported += 1;
            }
            // Do not count forwarding wrappers as independent exposed or hidden operations (M07, M08).
            if decl.forwards_to.is_some() {
                continue;
            }
            if externally_used.contains(&decl.id) {
                if shown_ops.insert(&decl.id) {
                    let owner = decl.owner.as_ref().unwrap_or(&decl.id);
                    *owner_shown_counts.entry(owner).or_insert(0) += 1;
                }
            } else if hidden_ops.insert(&decl.id) {
                if let Some(&m) = decl_mass.get(&decl.id) {
                    hidden_mass += m;
                } else {
                    all_hidden_joined = false;
                }
            }
        }

        let w = shown_ops.len();
        let h = hidden_ops.len();
        let shown_owners = owner_shown_counts.len();
        let max_owner_width = owner_shown_counts.values().copied().max().unwrap_or(0);
        let is_shallow = w > most_in_mind
            && w >= h
            && (shown_owners > most_in_mind || max_owner_width > most_in_mind);

        let mass_depth = if all_hidden_joined && !decl_mass.is_empty() {
            Some(hidden_mass / (1.0 + w as f64))
        } else {
            None
        };

        result.insert(
            mod_id.clone(),
            ModuleDepthMetrics {
                module: mod_id.clone(),
                primary_file: mod_rec
                    .source_files
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "<module>".to_string()),
                shown: w,
                hidden: h,
                declared_exported,
                shown_owners,
                max_owner_width,
                is_shallow,
                mass_depth,
            },
        );
    }

    result
}

/// Evaluates `module-depth-erosion` differentially between baseline and candidate metrics.
pub(crate) fn evaluate_module_depth_erosion(
    base: &BTreeMap<ModuleId, ModuleDepthMetrics>,
    head: &BTreeMap<ModuleId, ModuleDepthMetrics>,
    rule: &ModuleDepthErosionRule,
    most_in_mind: usize,
) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(rule.severity) else {
        return Vec::new();
    };

    let mut findings = Vec::new();
    for (mod_id, h) in head {
        let b = base.get(mod_id);
        let base_w = b.map_or(0, |m| m.shown);
        let base_h = b.map_or(0, |m| m.hidden);
        let base_shallow = b.is_some_and(|m| m.is_shallow);
        let base_owner_w = b.map_or(0, |m| m.max_owner_width);

        let newly_shallow = !base_shallow && h.is_shallow;
        let existing_shallow_worsened = base_shallow
            && h.is_shallow
            && (h.shown > base_w || h.hidden < base_h || h.max_owner_width > base_owner_w);

        // Pre-shallow interface growth + depth decline check (M04).
        let w_delta = h.shown.saturating_sub(base_w);
        let interface_grew = w_delta >= rule.min_new_operations
            && (base_w == 0 || (w_delta as f64 / base_w as f64) > rule.max_interface_growth);
        let depth_declined = match (b.and_then(|m| m.mass_depth), h.mass_depth) {
            (Some(bd), Some(hd)) if bd > 0.0 => (bd - hd) / bd > rule.max_depth_decline,
            _ => {
                // Fallback ratio depth = hidden / (1 + shown) when mass join is unavailable.
                let bd = base_h as f64 / (1.0 + base_w as f64);
                let hd = h.hidden as f64 / (1.0 + h.shown as f64);
                bd > 0.0 && (bd - hd) / bd > rule.max_depth_decline
            }
        };
        let pre_shallow_erosion = !h.is_shallow && interface_grew && depth_declined;

        if !newly_shallow && !existing_shallow_worsened && !pre_shallow_erosion {
            continue;
        }

        let reason = if newly_shallow {
            format!(
                "module became shallow (shown={}/{most_in_mind}, hidden={}, max_owner_width={})",
                h.shown, h.hidden, h.max_owner_width
            )
        } else if existing_shallow_worsened {
            format!(
                "existing shallow module worsened (shown {base_w} -> {}, hidden {base_h} -> {}, max_owner_width {base_owner_w} -> {})",
                h.shown, h.hidden, h.max_owner_width
            )
        } else {
            format!(
                "interface widened ({base_w} -> {}) while module depth declined",
                h.shown
            )
        };

        let mut props = BTreeMap::new();
        props.insert("module".to_string(), mod_id.0.clone());
        props.insert("base_shown".to_string(), base_w.to_string());
        props.insert("head_shown".to_string(), h.shown.to_string());
        props.insert("base_hidden".to_string(), base_h.to_string());
        props.insert("head_hidden".to_string(), h.hidden.to_string());
        props.insert("shown_owners".to_string(), h.shown_owners.to_string());
        props.insert("max_owner_width".to_string(), h.max_owner_width.to_string());
        props.insert(
            "declared_exported".to_string(),
            h.declared_exported.to_string(),
        );
        if let Some(d) = h.mass_depth {
            props.insert("head_mass_depth".to_string(), format!("{d:.2}"));
        }

        findings.push(ArchitectureFinding {
            rule_id: RULE_MODULE_DEPTH_EROSION.to_string(),
            severity,
            path: h.primary_file.clone(),
            line: 1,
            fingerprint: stable_finding_fingerprint(RULE_MODULE_DEPTH_EROSION, &[&mod_id.0]),
            message: format!("Module {} depth erosion: {reason}", mod_id.0),
            confidence: DeltaConfidence::Proven,
            related_locations: Vec::new(),
            properties: props,
        });
    }

    findings
}

/// Evaluates absolute `module-depth-erosion` audit findings (`scan` mode).
pub(crate) fn scan_module_depth(
    metrics: &BTreeMap<ModuleId, ModuleDepthMetrics>,
    rule: &ModuleDepthErosionRule,
    most_in_mind: usize,
) -> Vec<ArchitectureFinding> {
    let Some(severity) = ArchSeverity::from_rule_severity(rule.severity) else {
        return Vec::new();
    };
    let mut findings = Vec::new();
    for (mod_id, m) in metrics {
        if !m.is_shallow {
            continue;
        }
        let mut props = BTreeMap::new();
        props.insert("module".to_string(), mod_id.0.clone());
        props.insert("shown".to_string(), m.shown.to_string());
        props.insert("hidden".to_string(), m.hidden.to_string());
        props.insert("shown_owners".to_string(), m.shown_owners.to_string());
        props.insert("max_owner_width".to_string(), m.max_owner_width.to_string());

        findings.push(ArchitectureFinding {
            rule_id: RULE_MODULE_DEPTH_EROSION.to_string(),
            severity,
            path: m.primary_file.clone(),
            line: 1,
            fingerprint: stable_finding_fingerprint(
                RULE_MODULE_DEPTH_EROSION,
                &[&mod_id.0, "scan"],
            ),
            message: format!(
                "Shallow module {}: shown={} (> {most_in_mind}), hidden={}, max_owner_width={}",
                mod_id.0, m.shown, m.hidden, m.max_owner_width
            ),
            confidence: DeltaConfidence::Proven,
            related_locations: Vec::new(),
            properties: props,
        });
    }
    findings
}

fn is_depth_operation(kind: DeclarationKind) -> bool {
    matches!(
        kind,
        DeclarationKind::Function | DeclarationKind::Method | DeclarationKind::Accessor
    )
}

fn resolve_forwarding_target<'a>(
    start: &'a DeclarationId,
    decl_map: &BTreeMap<&'a DeclarationId, &'a DeclarationRecord>,
) -> &'a DeclarationId {
    let mut current = start;
    let mut visited: BTreeSet<&DeclarationId> = BTreeSet::new();
    // Bounded cycle-safe traversal.
    for _ in 0..16 {
        if !visited.insert(current) {
            break;
        }
        if let Some(rec) = decl_map.get(current)
            && let Some(next) = &rec.forwards_to
            && let Some((next_key, _)) = decl_map.get_key_value(next)
        {
            current = next_key;
            continue;
        }
        break;
    }
    current
}
