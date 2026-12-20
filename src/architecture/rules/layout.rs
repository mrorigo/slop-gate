// Rust guideline compliant 2026-12-20
//! Physical layout rules (`wide-directory` and `long-file`) requiring no semantic provider.

use std::collections::{BTreeMap, BTreeSet};

use crate::api::{EntryKind, SourceSnapshot};
use crate::architecture::graph::DeltaConfidence;
use crate::architecture::rules::{ArchSeverity, ArchitectureFinding, stable_finding_fingerprint};
use crate::config::{LongFileRule, WideDirectoryRule};

/// Stable rule identifier for wide directories.
pub const RULE_WIDE_DIRECTORY: &str = "wide-directory";

/// Stable rule identifier for long source files.
pub const RULE_LONG_FILE: &str = "long-file";

/// Counts physical lines in `bytes`, normalizing CRLF and handling missing trailing newline.
///
/// * Empty input `b""` -> `0` lines.
/// * `b"a"` -> `1` line.
/// * `b"a\n"` -> `1` line.
/// * `b"a\r\nb\r\n"` -> `2` lines.
/// * `b"a\nb"` -> `2` lines.
pub fn count_physical_lines(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    let newline_count = bytes.iter().filter(|&&b| b == b'\n').count();
    if bytes.ends_with(b"\n") {
        newline_count
    } else {
        newline_count + 1
    }
}

/// Evaluates `wide-directory` and `long-file` differentially between `base` and `head` snapshots.
///
/// Requires no external semantic provider. Existing violations that did not grow are not reported.
pub(crate) fn evaluate_layout_rules(
    base: &SourceSnapshot,
    head: &SourceSnapshot,
    wide_rule: &WideDirectoryRule,
    long_rule: &LongFileRule,
    exclude_tests: bool,
) -> Vec<ArchitectureFinding> {
    let mut findings = Vec::new();

    if let Some(severity) = ArchSeverity::from_rule_severity(wide_rule.severity) {
        let base_dirs = directory_children_map(base, exclude_tests);
        let head_dirs = directory_children_map(head, exclude_tests);

        for (dir, head_children) in &head_dirs {
            if head_children.len() <= wide_rule.max_children {
                continue;
            }
            let base_children = base_dirs.get(dir);
            let base_count = base_children.map_or(0, BTreeSet::len);
            // Trigger on threshold crossing or growth beyond an already breached limit (M15, M16).
            if head_children.len() <= base_count {
                continue;
            }
            let added_child = head_children
                .iter()
                .find(|c| base_children.is_none_or(|bc| !bc.contains(*c)))
                .cloned();
            let primary_path = added_child
                .as_deref()
                .map(|child| format!("{dir}/{child}"))
                .unwrap_or_else(|| dir.clone());

            let mut props = BTreeMap::new();
            props.insert("directory".to_string(), dir.clone());
            props.insert("base_children".to_string(), base_count.to_string());
            props.insert("head_children".to_string(), head_children.len().to_string());
            props.insert(
                "max_children".to_string(),
                wide_rule.max_children.to_string(),
            );

            findings.push(ArchitectureFinding {
                rule_id: RULE_WIDE_DIRECTORY.to_string(),
                severity,
                path: primary_path,
                line: 1,
                fingerprint: stable_finding_fingerprint(RULE_WIDE_DIRECTORY, &[dir]),
                message: format!(
                    "Directory {dir} grew from {base_count} to {} immediate children (limit {})",
                    head_children.len(),
                    wide_rule.max_children
                ),
                confidence: DeltaConfidence::Proven,
                related_locations: Vec::new(),
                properties: props,
            });
        }
    }

    if let Some(severity) = ArchSeverity::from_rule_severity(long_rule.severity) {
        let base_lines = file_line_counts(base, exclude_tests);
        let head_lines = file_line_counts(head, exclude_tests);

        for (path, &head_count) in &head_lines {
            if head_count <= long_rule.max_lines {
                continue;
            }
            let base_count = base_lines.get(path).copied().unwrap_or(0);
            // Trigger on threshold crossing or growth beyond an already breached limit (M17, M18).
            if head_count <= base_count {
                continue;
            }

            let mut props = BTreeMap::new();
            props.insert("base_lines".to_string(), base_count.to_string());
            props.insert("head_lines".to_string(), head_count.to_string());
            props.insert("max_lines".to_string(), long_rule.max_lines.to_string());

            findings.push(ArchitectureFinding {
                rule_id: RULE_LONG_FILE.to_string(),
                severity,
                path: path.clone(),
                line: 1,
                fingerprint: stable_finding_fingerprint(RULE_LONG_FILE, &[path]),
                message: format!(
                    "File {path} grew from {base_count} to {head_count} physical lines (limit {})",
                    long_rule.max_lines
                ),
                confidence: DeltaConfidence::Proven,
                related_locations: Vec::new(),
                properties: props,
            });
        }
    }

    findings
}

/// Evaluates absolute `wide-directory` and `long-file` audit findings (`scan` mode).
pub(crate) fn scan_layout_rules(
    snapshot: &SourceSnapshot,
    wide_rule: &WideDirectoryRule,
    long_rule: &LongFileRule,
    exclude_tests: bool,
) -> Vec<ArchitectureFinding> {
    let mut findings = Vec::new();

    if let Some(severity) = ArchSeverity::from_rule_severity(wide_rule.severity) {
        for (dir, children) in directory_children_map(snapshot, exclude_tests) {
            if children.len() <= wide_rule.max_children {
                continue;
            }
            let mut props = BTreeMap::new();
            props.insert("directory".to_string(), dir.clone());
            props.insert("children".to_string(), children.len().to_string());
            props.insert(
                "max_children".to_string(),
                wide_rule.max_children.to_string(),
            );

            findings.push(ArchitectureFinding {
                rule_id: RULE_WIDE_DIRECTORY.to_string(),
                severity,
                path: dir.clone(),
                line: 1,
                fingerprint: stable_finding_fingerprint(RULE_WIDE_DIRECTORY, &[&dir, "scan"]),
                message: format!(
                    "Directory {dir} has {} immediate children (limit {})",
                    children.len(),
                    wide_rule.max_children
                ),
                confidence: DeltaConfidence::Proven,
                related_locations: Vec::new(),
                properties: props,
            });
        }
    }

    if let Some(severity) = ArchSeverity::from_rule_severity(long_rule.severity) {
        for (path, lines) in file_line_counts(snapshot, exclude_tests) {
            if lines <= long_rule.max_lines {
                continue;
            }
            let mut props = BTreeMap::new();
            props.insert("lines".to_string(), lines.to_string());
            props.insert("max_lines".to_string(), long_rule.max_lines.to_string());

            findings.push(ArchitectureFinding {
                rule_id: RULE_LONG_FILE.to_string(),
                severity,
                path: path.clone(),
                line: 1,
                fingerprint: stable_finding_fingerprint(RULE_LONG_FILE, &[&path, "scan"]),
                message: format!(
                    "File {path} has {lines} physical lines (limit {})",
                    long_rule.max_lines
                ),
                confidence: DeltaConfidence::Proven,
                related_locations: Vec::new(),
                properties: props,
            });
        }
    }

    findings
}

fn directory_children_map(
    snapshot: &SourceSnapshot,
    exclude_tests: bool,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut dirs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for entry in &snapshot.entries {
        if entry.kind != EntryKind::File || !is_layout_included_source(&entry.path, exclude_tests) {
            continue;
        }
        let segments: Vec<&str> = entry.path.split('/').collect();
        // Skip repository root (depth 0); count immediate children for every non-root directory.
        for depth in 1..segments.len() {
            let dir = segments[..depth].join("/");
            let child = segments[depth].to_string();
            dirs.entry(dir).or_default().insert(child);
        }
    }
    dirs
}

fn file_line_counts(snapshot: &SourceSnapshot, exclude_tests: bool) -> BTreeMap<String, usize> {
    snapshot
        .entries
        .iter()
        .filter(|e| e.kind == EntryKind::File && is_layout_included_source(&e.path, exclude_tests))
        .map(|e| (e.path.clone(), count_physical_lines(&e.bytes)))
        .collect()
}

fn is_layout_included_source(path: &str, exclude_tests: bool) -> bool {
    let is_excluded_dir = path.split('/').any(|seg| {
        matches!(
            seg,
            "target" | "node_modules" | ".git" | "__pycache__" | ".venv" | "dist" | "build"
        )
    });
    if is_excluded_dir {
        return false;
    }
    let is_source = path.ends_with(".rs")
        || path.ends_with(".py")
        || path.ends_with(".ts")
        || path.ends_with(".tsx")
        || path.ends_with(".mts");
    if !is_source {
        return false;
    }
    if exclude_tests
        && (path.starts_with("tests/")
            || path.contains("/tests/")
            || path.contains("/__tests__/")
            || path.ends_with("_test.rs")
            || path.ends_with("_test.py")
            || path.ends_with(".test.ts")
            || path.ends_with(".test.tsx")
            || path.ends_with(".spec.ts")
            || path.ends_with(".spec.tsx"))
    {
        return false;
    }
    true
}
