// Rust guideline compliant 2026-12-20
//! Directed architecture graph projections, iterative Tarjan SCCs, and differential comparison.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::architecture::facts::{
    Capability, ContextId, DeclarationId, DeclarationKind, DeclarationRecord, ModuleId,
    ModuleRecord, ReferenceRecord, ReferenceTarget, ScopeStatus, SemanticCoverage, SourceSpan,
};
use crate::architecture::identity::RenameMap;
use crate::error::{AppError, AppResult};

/// Graph projection mode for module-level analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleProjectionKind {
    /// Includes both type-level and runtime dependencies.
    Knowledge,
    /// Includes only positively classified runtime dependencies (excludes type-only edges).
    Runtime,
}

/// A directed edge between two canonical graph nodes with deduplicated evidence sites.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectedEdge {
    /// Source node identifier.
    pub from: String,
    /// Target node identifier.
    pub to: String,
    /// Sorted unique source spans providing evidence for this edge.
    pub sites: Vec<SourceSpan>,
}

/// Deterministic directed graph for one build/toolchain context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectedGraph {
    /// Build/toolchain context represented by this graph.
    pub context: ContextId,
    /// Sorted canonical vertex identifiers.
    pub vertices: BTreeSet<String>,
    /// Canonical adjacency map: `from -> { to -> sorted unique sites }`.
    pub adjacency: BTreeMap<String, BTreeMap<String, Vec<SourceSpan>>>,
}

impl DirectedGraph {
    /// Creates an empty directed graph for the given context.
    pub fn new(context: ContextId) -> Self {
        Self {
            context,
            vertices: BTreeSet::new(),
            adjacency: BTreeMap::new(),
        }
    }

    /// Inserts a vertex into the graph.
    pub fn add_vertex(&mut self, id: impl Into<String>) {
        self.vertices.insert(id.into());
    }

    /// Inserts a directed edge `from -> to` with an evidence site, ignoring self-edges.
    ///
    /// Returns `true` if the edge was recorded (i.e. `from != to`).
    pub fn add_edge(&mut self, from: String, to: String, site: Option<SourceSpan>) -> bool {
        if from == to {
            self.vertices.insert(from);
            return false;
        }
        self.vertices.insert(from.clone());
        self.vertices.insert(to.clone());
        let sites = self
            .adjacency
            .entry(from)
            .or_default()
            .entry(to)
            .or_default();
        if let Some(span) = site
            && !sites.contains(&span)
        {
            sites.push(span);
            sites.sort();
        }
        true
    }

    /// Returns the total number of distinct directed edges in this graph.
    pub fn edge_count(&self) -> usize {
        self.adjacency.values().map(BTreeMap::len).sum()
    }

    /// Returns all distinct directed `(from, to)` pairs in sorted canonical order.
    pub fn edge_pairs(&self) -> BTreeSet<(String, String)> {
        let mut pairs = BTreeSet::new();
        for (from, targets) in &self.adjacency {
            for to in targets.keys() {
                pairs.insert((from.clone(), to.clone()));
            }
        }
        pairs
    }

    /// Computes all strongly connected components using an iterative Tarjan algorithm.
    ///
    /// Runs in `O(V + E)` time with zero recursion to avoid stack overflow on large graphs.
    /// Each component's members are sorted lexicographically, and components are sorted
    /// by their lexicographically smallest member.
    ///
    /// # Returns
    /// All SCCs (including singletons) in deterministic canonical order.
    pub fn strongly_connected_components(&self) -> Vec<Vec<String>> {
        let nodes: Vec<&String> = self.vertices.iter().collect();
        let n = nodes.len();
        if n == 0 {
            return Vec::new();
        }

        let id_to_idx: BTreeMap<&str, usize> = nodes
            .iter()
            .enumerate()
            .map(|(i, s)| (s.as_str(), i))
            .collect();

        let mut adj_idx: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, node) in nodes.iter().enumerate() {
            if let Some(targets) = self.adjacency.get(*node) {
                for target in targets.keys() {
                    if let Some(&t_idx) = id_to_idx.get(target.as_str()) {
                        adj_idx[i].push(t_idx);
                    }
                }
            }
        }

        let mut index_counter: usize = 0;
        let mut indices: Vec<Option<usize>> = vec![None; n];
        let mut lowlink: Vec<usize> = vec![0; n];
        let mut on_stack: Vec<bool> = vec![false; n];
        let mut tarjan_stack: Vec<usize> = Vec::new();
        let mut components: Vec<Vec<String>> = Vec::new();

        // Iterative call stack storing (node_idx, next_neighbor_offset).
        let mut call_stack: Vec<(usize, usize)> = Vec::new();

        for start in 0..n {
            if indices[start].is_some() {
                continue;
            }
            indices[start] = Some(index_counter);
            lowlink[start] = index_counter;
            index_counter += 1;
            tarjan_stack.push(start);
            on_stack[start] = true;
            call_stack.push((start, 0));

            while let Some((v, next_edge)) = call_stack.last_mut() {
                let v_idx = *v;
                if *next_edge < adj_idx[v_idx].len() {
                    let w = adj_idx[v_idx][*next_edge];
                    *next_edge += 1;
                    if indices[w].is_none() {
                        indices[w] = Some(index_counter);
                        lowlink[w] = index_counter;
                        index_counter += 1;
                        tarjan_stack.push(w);
                        on_stack[w] = true;
                        call_stack.push((w, 0));
                    } else if on_stack[w]
                        && let Some(w_index) = indices[w]
                    {
                        lowlink[v_idx] = lowlink[v_idx].min(w_index);
                    }
                } else {
                    call_stack.pop();
                    if let Some(&(parent, _)) = call_stack.last() {
                        lowlink[parent] = lowlink[parent].min(lowlink[v_idx]);
                    }
                    if Some(lowlink[v_idx]) == indices[v_idx] {
                        let mut comp = Vec::new();
                        while let Some(w) = tarjan_stack.pop() {
                            on_stack[w] = false;
                            comp.push(nodes[w].clone());
                            if w == v_idx {
                                break;
                            }
                        }
                        comp.sort();
                        components.push(comp);
                    }
                }
            }
        }

        components.sort();
        components
    }

    /// Computes a deterministic shortest cycle witness containing `(start, next)` within `members`.
    ///
    /// Performs BFS over canonically sorted adjacency restricted to `members` to find
    /// the lexicographically smallest shortest return path from `next` back to `start`.
    ///
    /// # Returns
    /// A path `[start, next, ..., start]`, or `None` if no return path exists in `members`.
    pub fn shortest_cycle_witness(
        &self,
        members: &BTreeSet<String>,
        start: &str,
        next: &str,
    ) -> Option<Vec<String>> {
        if !members.contains(start) || !members.contains(next) {
            return None;
        }
        let mut queue: VecDeque<String> = VecDeque::new();
        let mut parent: BTreeMap<String, String> = BTreeMap::new();
        let mut visited: BTreeSet<String> = BTreeSet::new();

        queue.push_back(next.to_string());
        visited.insert(next.to_string());

        while let Some(curr) = queue.pop_front() {
            if curr == start {
                let mut path = vec![start.to_string()];
                let mut cursor = curr;
                while cursor != next {
                    let prev = parent.get(&cursor)?.clone();
                    path.push(prev.clone());
                    cursor = prev;
                }
                path.push(start.to_string());
                path.reverse();
                return Some(path);
            }
            if let Some(targets) = self.adjacency.get(&curr) {
                for target in targets.keys() {
                    if members.contains(target) && visited.insert(target.clone()) {
                        parent.insert(target.clone(), curr.clone());
                        queue.push_back(target.clone());
                    }
                }
            }
        }
        None
    }
}

/// Projects validated modules, declarations, and references into per-context sibling module graphs.
///
/// Inter-module references within the same project are projected to immediate sibling modules
/// beneath their least common ancestor (LCA). Parent-to-child and child-to-parent references
/// do not emit sibling edges.
///
/// # Arguments
/// * `modules` - Canonical module records.
/// * `declarations` - Canonical declaration records.
/// * `references` - Canonical reference records.
/// * `projection` - Whether to include type-only references (`Knowledge`) or runtime only (`Runtime`).
/// * `exclude_tests` - Whether to exclude modules marked `is_test`.
/// * `exclude_generated` - Whether to exclude modules marked `is_generated`.
///
/// # Returns
/// A map from [`ContextId`] to its projected sibling-module [`DirectedGraph`].
/// Filters modules according to trusted `exclude_tests` and `exclude_generated` flags.
pub(crate) fn active_module_map(
    modules: &[ModuleRecord],
    exclude_tests: bool,
    exclude_generated: bool,
) -> BTreeMap<&ModuleId, &ModuleRecord> {
    modules
        .iter()
        .filter(|m| (!exclude_tests || !m.is_test) && (!exclude_generated || !m.is_generated))
        .map(|m| (&m.id, m))
        .collect()
}

/// Projects validated modules, declarations, and references into per-context sibling module graphs.
pub fn project_sibling_module_graphs(
    modules: &[ModuleRecord],
    declarations: &[DeclarationRecord],
    references: &[ReferenceRecord],
    projection: ModuleProjectionKind,
    exclude_tests: bool,
    exclude_generated: bool,
) -> BTreeMap<ContextId, DirectedGraph> {
    let mod_map = active_module_map(modules, exclude_tests, exclude_generated);

    let decl_to_mod: BTreeMap<&DeclarationId, &ModuleId> = declarations
        .iter()
        .filter(|d| mod_map.contains_key(&d.module))
        .map(|d| (&d.id, &d.module))
        .collect();

    let mut graphs: BTreeMap<ContextId, DirectedGraph> = BTreeMap::new();

    for reference in references {
        if projection == ModuleProjectionKind::Runtime && !is_runtime_reference(reference) {
            continue;
        }
        let ReferenceTarget::Internal(target_decl) = &reference.target else {
            continue;
        };
        let (Some(&from_mod), Some(&to_mod)) = (
            decl_to_mod.get(&reference.from),
            decl_to_mod.get(target_decl),
        ) else {
            continue;
        };
        if from_mod == to_mod {
            continue;
        }
        let (Some(src_rec), Some(dst_rec)) = (mod_map.get(from_mod), mod_map.get(to_mod)) else {
            continue;
        };
        if src_rec.project != dst_rec.project {
            continue;
        }

        let graph = graphs
            .entry(reference.context.clone())
            .or_insert_with(|| DirectedGraph::new(reference.context.clone()));

        if let Some((sib_from, sib_to)) = sibling_pair_under_lca(from_mod, to_mod, &mod_map) {
            graph.add_edge(
                sib_from.0.clone(),
                sib_to.0.clone(),
                Some(reference.site.clone()),
            );
        }
    }

    // Ensure all active modules appear as vertices in every discovered context graph.
    for graph in graphs.values_mut() {
        for mod_id in mod_map.keys() {
            graph.add_vertex(mod_id.0.clone());
        }
    }

    graphs
}

/// Projects validated declarations and references into per-context declaration knowledge graphs.
///
/// Members (fields, methods, accessors) are grouped under their owning declaration when present.
/// Synthetic [`DeclarationKind::ModuleScope`] nodes and self-edges are excluded.
pub fn project_declaration_graphs(
    modules: &[ModuleRecord],
    declarations: &[DeclarationRecord],
    references: &[ReferenceRecord],
    exclude_tests: bool,
    exclude_generated: bool,
) -> BTreeMap<ContextId, DirectedGraph> {
    let active_mods: BTreeSet<&ModuleId> = modules
        .iter()
        .filter(|m| (!exclude_tests || !m.is_test) && (!exclude_generated || !m.is_generated))
        .map(|m| &m.id)
        .collect();

    let decl_map: BTreeMap<&DeclarationId, &DeclarationRecord> = declarations
        .iter()
        .filter(|d| active_mods.contains(&d.module))
        .map(|d| (&d.id, d))
        .collect();

    let mut graphs: BTreeMap<ContextId, DirectedGraph> = BTreeMap::new();

    for reference in references {
        let ReferenceTarget::Internal(target_id) = &reference.target else {
            continue;
        };
        let (Some(src), Some(dst)) = (decl_map.get(&reference.from), decl_map.get(target_id))
        else {
            continue;
        };
        if src.kind == DeclarationKind::ModuleScope || dst.kind == DeclarationKind::ModuleScope {
            continue;
        }
        let src_group = top_owner(&src.id, &decl_map);
        let dst_group = top_owner(&dst.id, &decl_map);
        if src_group == dst_group {
            continue;
        }

        let graph = graphs
            .entry(reference.context.clone())
            .or_insert_with(|| DirectedGraph::new(reference.context.clone()));
        graph.add_edge(
            src_group.0.clone(),
            dst_group.0.clone(),
            Some(reference.site.clone()),
        );
    }

    graphs
}

fn is_runtime_reference(reference: &ReferenceRecord) -> bool {
    if reference.type_only {
        return false;
    }
    if reference.kinds.is_empty() {
        return true;
    }
    reference.kinds.iter().any(|k| k.is_runtime())
}

fn top_owner<'a>(
    id: &'a DeclarationId,
    decl_map: &BTreeMap<&'a DeclarationId, &'a DeclarationRecord>,
) -> &'a DeclarationId {
    let mut current = id;
    while let Some(rec) = decl_map.get(current) {
        if let Some(owner) = &rec.owner
            && let Some((owner_key, _)) = decl_map.get_key_value(owner)
        {
            current = owner_key;
            continue;
        }
        break;
    }
    current
}

/// Computes the immediate sibling ancestors `(a_child, b_child)` under the LCA of `a` and `b`.
///
/// Returns `None` if `a` is an ancestor of `b` or `b` is an ancestor of `a`.
fn sibling_pair_under_lca<'a>(
    a: &'a ModuleId,
    b: &'a ModuleId,
    mod_map: &BTreeMap<&'a ModuleId, &'a ModuleRecord>,
) -> Option<(&'a ModuleId, &'a ModuleId)> {
    let chain_a = ancestor_chain(a, mod_map);
    let chain_b = ancestor_chain(b, mod_map);

    let min_len = chain_a.len().min(chain_b.len());
    let mut common = 0;
    while common < min_len && chain_a[common] == chain_b[common] {
        common += 1;
    }

    // One module is an ancestor of (or identical to) the other -> not siblings.
    if common == chain_a.len() || common == chain_b.len() {
        return None;
    }

    Some((chain_a[common], chain_b[common]))
}

fn ancestor_chain<'a>(
    id: &'a ModuleId,
    mod_map: &BTreeMap<&'a ModuleId, &'a ModuleRecord>,
) -> Vec<&'a ModuleId> {
    let mut chain = Vec::new();
    let mut current = Some(id);
    while let Some(curr) = current {
        chain.push(curr);
        current = mod_map
            .get(curr)
            .and_then(|rec| rec.parent.as_ref())
            .and_then(|parent| mod_map.get_key_value(parent).map(|(k, _)| *k));
    }
    chain.reverse();
    chain
}

/// Confidence level of a differential architectural observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeltaConfidence {
    /// Both base and head have adequate scope coverage; delta is proven.
    Proven,
    /// Head exhibits the condition, but base coverage was incomplete; observational only.
    Observational,
}

/// Differential status of one cyclic strongly connected component in the head graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CyclicComponentDelta {
    /// Sorted canonical member identifiers of the head SCC (`len >= 2`).
    pub members: Vec<String>,
    /// Newly mutually reachable unordered pairs (`choose(|C|, 2) - sum_i choose(|C ∩ B_i|, 2)`).
    pub new_mutual_pairs: u64,
    /// Distinct directed internal edges present in head SCC that were not present in base.
    pub new_internal_edges: Vec<(String, String)>,
    /// Deterministic cycle witness path `[u, v, ..., u]`, if available.
    pub witness: Option<Vec<String>>,
    /// Whether base coverage was sufficient to prove this is a regression.
    pub confidence: DeltaConfidence,
}

/// Per-vertex coupling diff tracking added, removed, and net outgoing/incoming edges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CouplingDelta {
    /// Vertex identifier in candidate space.
    pub vertex: String,
    /// Outgoing distinct internal dependency count in base (0 if new vertex).
    pub base_outgoing: usize,
    /// Outgoing distinct internal dependency count in head.
    pub head_outgoing: usize,
    /// Distinct outgoing target vertices newly added in head.
    pub added_outgoing: Vec<String>,
    /// Distinct outgoing target vertices removed from base.
    pub removed_outgoing: Vec<String>,
    /// Incoming distinct internal dependency count in base.
    pub base_incoming: usize,
    /// Incoming distinct internal dependency count in head.
    pub head_incoming: usize,
}

/// Complete differential comparison between a baseline and candidate graph in one context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphDiff {
    /// Build/toolchain context compared.
    pub context: ContextId,
    /// Cyclic components in head with new mutual pairs or new internal edges.
    pub cyclic_deltas: Vec<CyclicComponentDelta>,
    /// Number of baseline cyclic components that were split or eliminated in head.
    pub improved_cycles: usize,
    /// Per-vertex coupling changes.
    pub coupling_deltas: Vec<CouplingDelta>,
}

/// Computes `n * (n - 1) / 2` using checked arithmetic.
///
/// # Errors
/// Returns [`AppError::BudgetExceeded`] on integer overflow.
pub fn choose_two(n: usize) -> AppResult<u64> {
    let n_u64 = u64::try_from(n)
        .map_err(|_| AppError::BudgetExceeded("component size exceeds u64".to_string()))?;
    if n_u64 < 2 {
        return Ok(0);
    }
    n_u64
        .checked_mul(n_u64 - 1)
        .map(|prod| prod / 2)
        .ok_or_else(|| AppError::BudgetExceeded("checked pair count overflow".to_string()))
}

/// Compares a baseline [`DirectedGraph`] against a candidate [`DirectedGraph`] in the same context.
///
/// # Arguments
/// * `base` - Validated baseline graph.
/// * `head` - Validated candidate graph.
/// * `renames` - Validated injective rename map normalizing candidate IDs to base IDs.
/// * `incomplete_base_vertices` - Set of base vertex IDs whose baseline coverage was incomplete.
///
/// # Errors
/// Returns [`AppError::Invalid`] if graph contexts differ or [`AppError::BudgetExceeded`] on
/// checked arithmetic overflow.
pub fn compare_graphs(
    base: &DirectedGraph,
    head: &DirectedGraph,
    renames: &RenameMap,
    incomplete_base_vertices: &BTreeSet<String>,
) -> AppResult<GraphDiff> {
    if base.context != head.context {
        return Err(AppError::invalid(
            "graph comparison",
            format!(
                "cannot compare mismatched contexts {:?} and {:?}",
                base.context.0, head.context.0
            ),
        ));
    }

    let base_sccs = base.strongly_connected_components();
    let head_sccs = head.strongly_connected_components();

    // Map each base vertex to its base SCC index.
    let mut base_scc_of: BTreeMap<&str, usize> = BTreeMap::new();
    for (idx, comp) in base_sccs.iter().enumerate() {
        for v in comp {
            base_scc_of.insert(v.as_str(), idx);
        }
    }

    let base_edges = base.edge_pairs();
    let base_mod_set: BTreeSet<ModuleId> = base.vertices.iter().cloned().map(ModuleId).collect();

    let map_head_to_base = |head_v: &str| -> Option<String> {
        let mid = ModuleId(head_v.to_string());
        renames
            .match_module_to_base(&mid, &base_mod_set)
            .map(|b| b.0.clone())
    };

    let mut cyclic_deltas = Vec::new();
    for comp in &head_sccs {
        if comp.len() < 2 {
            continue;
        }
        let comp_set: BTreeSet<String> = comp.iter().cloned().collect();

        // Count intersection sizes with each base SCC.
        let mut intersection_counts: BTreeMap<usize, usize> = BTreeMap::new();
        let mut has_incomplete_base = false;
        for head_v in comp {
            if let Some(base_v) = map_head_to_base(head_v) {
                if incomplete_base_vertices.contains(&base_v) {
                    has_incomplete_base = true;
                }
                if let Some(&scc_idx) = base_scc_of.get(base_v.as_str()) {
                    *intersection_counts.entry(scc_idx).or_insert(0) += 1;
                }
            }
        }

        let total_pairs = choose_two(comp.len())?;
        let mut existing_pairs: u64 = 0;
        for &count in intersection_counts.values() {
            existing_pairs = existing_pairs
                .checked_add(choose_two(count)?)
                .ok_or_else(|| {
                    AppError::BudgetExceeded("checked existing pair sum overflow".to_string())
                })?;
        }
        let new_mutual_pairs = total_pairs.saturating_sub(existing_pairs);

        // Identify distinct newly added internal edges within this head SCC.
        let mut new_internal_edges = Vec::new();
        for u in comp {
            if let Some(targets) = head.adjacency.get(u) {
                for v in targets.keys() {
                    if !comp_set.contains(v) {
                        continue;
                    }
                    let existed_in_base = match (map_head_to_base(u), map_head_to_base(v)) {
                        (Some(bu), Some(bv)) => base_edges.contains(&(bu, bv)),
                        _ => false,
                    };
                    if !existed_in_base {
                        new_internal_edges.push((u.clone(), v.clone()));
                    }
                }
            }
        }
        new_internal_edges.sort();

        let witness_edge = new_internal_edges.first().cloned().or_else(|| {
            // Fall back to lexicographically smallest internal edge.
            comp.iter().find_map(|u| {
                head.adjacency.get(u).and_then(|targets| {
                    targets
                        .keys()
                        .find(|v| comp_set.contains(*v))
                        .map(|v| (u.clone(), v.clone()))
                })
            })
        });
        let witness = witness_edge
            .as_ref()
            .and_then(|(u, v)| head.shortest_cycle_witness(&comp_set, u, v));

        let confidence = if has_incomplete_base {
            DeltaConfidence::Observational
        } else {
            DeltaConfidence::Proven
        };

        cyclic_deltas.push(CyclicComponentDelta {
            members: comp.clone(),
            new_mutual_pairs,
            new_internal_edges,
            witness,
            confidence,
        });
    }

    // Count baseline cyclic SCCs that are no longer mutually reachable in head.
    let head_scc_of: BTreeMap<&str, usize> = head_sccs
        .iter()
        .enumerate()
        .flat_map(|(i, c)| c.iter().map(move |v| (v.as_str(), i)))
        .collect();
    let mut base_to_head: BTreeMap<String, String> = BTreeMap::new();
    for hv in &head.vertices {
        if let Some(bv) = map_head_to_base(hv) {
            base_to_head.insert(bv, hv.clone());
        }
    }
    let mut improved_cycles = 0;
    for base_comp in &base_sccs {
        if base_comp.len() < 2 {
            continue;
        }
        let mut head_groups: BTreeSet<Option<usize>> = BTreeSet::new();
        let mut any_missing = false;
        for bv in base_comp {
            if let Some(hv) = base_to_head.get(bv) {
                head_groups.insert(head_scc_of.get(hv.as_str()).copied());
            } else {
                any_missing = true;
            }
        }
        if any_missing || head_groups.len() > 1 {
            improved_cycles += 1;
        }
    }

    // Compute per-vertex coupling deltas.
    let base_incoming = compute_incoming_counts(base);
    let head_incoming = compute_incoming_counts(head);
    let mut coupling_deltas = Vec::new();
    for hv in &head.vertices {
        let head_out: BTreeSet<String> = head
            .adjacency
            .get(hv)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let base_v = map_head_to_base(hv);
        let base_out_in_base: BTreeSet<String> = base_v
            .as_ref()
            .and_then(|bv| base.adjacency.get(bv))
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();

        let mut added_outgoing = Vec::new();
        for target_h in &head_out {
            let existed = map_head_to_base(target_h)
                .is_some_and(|target_b| base_out_in_base.contains(&target_b));
            if !existed {
                added_outgoing.push(target_h.clone());
            }
        }
        added_outgoing.sort();

        let mut removed_outgoing = Vec::new();
        for target_b in &base_out_in_base {
            let still_present = base_to_head
                .get(target_b)
                .is_some_and(|target_h| head_out.contains(target_h));
            if !still_present {
                removed_outgoing.push(target_b.clone());
            }
        }
        removed_outgoing.sort();

        coupling_deltas.push(CouplingDelta {
            vertex: hv.clone(),
            base_outgoing: base_out_in_base.len(),
            head_outgoing: head_out.len(),
            added_outgoing,
            removed_outgoing,
            base_incoming: base_v
                .as_ref()
                .and_then(|bv| base_incoming.get(bv))
                .copied()
                .unwrap_or(0),
            head_incoming: head_incoming.get(hv).copied().unwrap_or(0),
        });
    }

    Ok(GraphDiff {
        context: head.context.clone(),
        cyclic_deltas,
        improved_cycles,
        coupling_deltas,
    })
}

/// Identifies base vertices whose scope coverage for `required_capability` is not `Complete`.
pub fn incomplete_vertices_from_coverage(
    modules: &[ModuleRecord],
    coverage: &[SemanticCoverage],
    context: &ContextId,
    required_capability: Capability,
) -> BTreeSet<String> {
    let mut incomplete = BTreeSet::new();
    for module in modules {
        let mut module_complete = false;
        let mut saw_failure_or_partial = false;
        for cov in coverage {
            if &cov.context != context || cov.capability != required_capability {
                continue;
            }
            let applies = cov.project == module.project
                && match &cov.file {
                    None => true,
                    Some(f) => module.source_files.contains(f),
                };
            if !applies {
                continue;
            }
            match cov.status {
                ScopeStatus::Complete => module_complete = true,
                ScopeStatus::ExcludedByTrustedPolicy => {}
                ScopeStatus::Partial
                | ScopeStatus::Unsupported
                | ScopeStatus::Failed
                | ScopeStatus::Cancelled
                | ScopeStatus::BudgetExceeded => saw_failure_or_partial = true,
            }
        }
        if saw_failure_or_partial || !module_complete {
            incomplete.insert(module.id.0.clone());
        }
    }
    incomplete
}

fn compute_incoming_counts(graph: &DirectedGraph) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for targets in graph.adjacency.values() {
        for target in targets.keys() {
            *counts.entry(target.clone()).or_insert(0) += 1;
        }
    }
    counts
}
