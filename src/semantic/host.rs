// Rust guideline compliant 2026-12-20
//! Host-side semantic provider trait, controlled workspace materialization, and bounded command execution.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::api::{EntryKind, SourceSnapshot};
use crate::architecture::{
    ContextId, DeclarationId, DeclarationKind, DeclarationRecord, Digest, Language, ModuleId,
    ModuleRecord, Origin, ProjectId, ProviderDescriptor, SemanticFactBundle, SourceSpan,
    Visibility, compute_snapshot_fingerprint,
};
use crate::error::{AppError, AppResult};
use crate::path::is_relative_path;

/// Execution trust boundary for host semantic provider invocations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionTrustMode {
    /// Default restricted mode: refuses providers known to run build scripts, proc macros,
    /// or untrusted candidate code (such as raw `rust-analyzer scip`).
    Restricted,
    /// Caller attests the provider executes inside an isolated, no-network, no-secret sandbox
    /// with read-only inputs and bounded CPU/memory/process limits.
    IsolatedSandbox,
}

/// Resource bounds enforced by the semantic host around external provider processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostLimits {
    /// Maximum wall-clock duration allowed per provider invocation.
    pub timeout: Duration,
    /// Maximum captured stdout bytes from a provider process.
    pub max_stdout_bytes: usize,
    /// Maximum captured stderr diagnostic bytes from a provider process.
    pub max_stderr_bytes: usize,
    /// Maximum output file bytes read from a provider (e.g. SCIP file).
    pub max_output_file_bytes: usize,
}

impl Default for HostLimits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            max_stdout_bytes: 16 * 1024 * 1024,
            max_stderr_bytes: 256 * 1024,
            max_output_file_bytes: 128 * 1024 * 1024,
        }
    }
}

/// Caller-supplied request for one host semantic provider run.
#[derive(Debug, Clone)]
pub struct SemanticRequest {
    /// Immutable source snapshot to analyze.
    pub snapshot: SourceSnapshot,
    /// Logical project identifier.
    pub project: ProjectId,
    /// Explicit build/toolchain/feature context identifier.
    pub context: ContextId,
    /// Execution trust boundary attested by the host/CI environment.
    pub trust_mode: ExecutionTrustMode,
    /// Explicit resource bounds.
    pub limits: HostLimits,
}

/// Host-side semantic provider interface.
///
/// The pure architecture core never calls this trait; only explicit CLI/host
/// orchestration invokes providers to produce validated [`SemanticFactBundle`]s.
pub trait SemanticProvider {
    /// Returns the provider's static descriptor and advertised capabilities.
    fn descriptor(&self) -> ProviderDescriptor;

    /// Collects normalized semantic facts for `request`.
    ///
    /// # Arguments
    /// * `request` - Immutable snapshot, project/context metadata, and trust/resource limits.
    /// * `cancellation` - Cooperative cancellation flag checked during execution.
    ///
    /// # Errors
    /// Returns an error on policy/sandbox refusal, operational failure, cancellation, or
    /// resource budget exhaustion.
    fn collect(
        &self,
        request: &SemanticRequest,
        cancellation: &AtomicBool,
    ) -> AppResult<SemanticFactBundle>;
}

/// Specification of an external provider command executed by [`HostCommandRunner`].
#[derive(Debug, Clone)]
pub struct CommandSpec {
    /// Trusted executable path (never sourced from candidate repository config).
    pub executable: PathBuf,
    /// Command-line arguments.
    pub args: Vec<String>,
    /// Working directory for the child process.
    pub cwd: PathBuf,
    /// Explicit environment variables passed to the child process.
    pub env: BTreeMap<String, String>,
    /// Whether to clear inherited environment variables except `PATH`/`HOME`/`TMPDIR`.
    pub scrub_env: bool,
}

/// Bounded output captured from an external provider process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// Process exit code, or `None` if terminated by signal.
    pub exit_code: Option<i32>,
    /// Captured stdout bytes (truncated/checked against [`HostLimits::max_stdout_bytes`]).
    pub stdout: Vec<u8>,
    /// Captured stderr diagnostic bytes (bounded by [`HostLimits::max_stderr_bytes`]).
    pub stderr: Vec<u8>,
    /// Whether stderr was truncated because it exceeded [`HostLimits::max_stderr_bytes`].
    pub stderr_truncated: bool,
}

/// Mockable command execution boundary (`M-MOCKABLE-SYSCALLS`) for external providers.
pub trait HostCommandRunner: Send + Sync {
    /// Executes `spec` under `limits` and cooperative `cancellation`.
    ///
    /// # Errors
    /// Returns [`AppError::Cancelled`], [`AppError::BudgetExceeded`], or [`AppError::Io`].
    fn run(
        &self,
        spec: &CommandSpec,
        limits: &HostLimits,
        cancellation: &AtomicBool,
    ) -> AppResult<CommandOutput>;
}

/// Production [`HostCommandRunner`] backed by `std::process::Command`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCommandRunner;

impl HostCommandRunner for SystemCommandRunner {
    fn run(
        &self,
        spec: &CommandSpec,
        limits: &HostLimits,
        cancellation: &AtomicBool,
    ) -> AppResult<CommandOutput> {
        if cancellation.load(Ordering::Relaxed) {
            return Err(AppError::Cancelled);
        }

        let mut cmd = Command::new(&spec.executable);
        cmd.args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if spec.scrub_env {
            cmd.env_clear();
            for key in ["PATH", "HOME", "TMPDIR", "RUSTUP_HOME", "CARGO_HOME"] {
                if let Ok(val) = std::env::var(key) {
                    cmd.env(key, val);
                }
            }
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }

        let mut child = cmd.spawn().map_err(|source| AppError::Io {
            operation: "spawn semantic provider",
            path: spec.executable.clone(),
            source,
        })?;

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let max_stdout = limits.max_stdout_bytes;
        let max_stderr = limits.max_stderr_bytes;

        let stdout_thread = std::thread::spawn(move || read_bounded(stdout_pipe, max_stdout));
        let stderr_thread = std::thread::spawn(move || read_bounded(stderr_pipe, max_stderr));

        let start = Instant::now();
        let status = loop {
            if cancellation.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AppError::Cancelled);
            }
            if start.elapsed() > limits.timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AppError::BudgetExceeded(format!(
                    "provider {:?} exceeded wall-clock timeout of {}s",
                    spec.executable,
                    limits.timeout.as_secs()
                )));
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(15)),
                Err(source) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AppError::Io {
                        operation: "wait for semantic provider",
                        path: spec.executable.clone(),
                        source,
                    });
                }
            }
        };

        let (stdout, stdout_truncated) = stdout_thread
            .join()
            .map_err(|_| AppError::invalid("provider stdout", "stdout reader thread panicked"))??;
        let (stderr, stderr_truncated) = stderr_thread
            .join()
            .map_err(|_| AppError::invalid("provider stderr", "stderr reader thread panicked"))??;

        if stdout_truncated {
            return Err(AppError::BudgetExceeded(format!(
                "provider {:?} stdout exceeded max_stdout_bytes {}",
                spec.executable, limits.max_stdout_bytes
            )));
        }

        Ok(CommandOutput {
            exit_code: status.code(),
            stdout,
            stderr,
            stderr_truncated,
        })
    }
}

fn read_bounded<R: Read>(mut pipe: Option<R>, limit: usize) -> AppResult<(Vec<u8>, bool)> {
    let Some(reader) = pipe.as_mut() else {
        return Ok((Vec::new(), false));
    };
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    let mut truncated = false;
    loop {
        let n = reader.read(&mut buf).map_err(|source| AppError::Io {
            operation: "read provider pipe",
            path: PathBuf::from("<pipe>"),
            source,
        })?;
        if n == 0 {
            break;
        }
        if out.len() < limit {
            let take = (limit - out.len()).min(n);
            out.extend_from_slice(&buf[..take]);
            if take < n {
                truncated = true;
            }
        } else {
            truncated = true;
        }
    }
    Ok((out, truncated))
}

/// Temporary directory holding a safely materialized [`SourceSnapshot`] for provider execution.
///
/// Automatically cleans up the directory on drop.
#[derive(Debug)]
pub struct MaterializedSnapshot {
    root: PathBuf,
    snapshot_fingerprint: Digest,
}

impl MaterializedSnapshot {
    /// Materializes regular files from `snapshot` into a fresh temporary directory.
    ///
    /// Validates paths and rejects traversal, duplicate paths, case collisions, and symlinks
    /// (symlinks are never created or followed during materialization).
    ///
    /// # Errors
    /// Returns [`AppError::InvalidSnapshot`] or [`AppError::Io`].
    pub fn create(snapshot: &SourceSnapshot, label: &str) -> AppResult<Self> {
        let snapshot_fingerprint = compute_snapshot_fingerprint(snapshot)?;
        let unique = format!(
            "slop-gate-{}-{}-{}",
            sanitize_label(label),
            std::process::id(),
            &snapshot_fingerprint.as_str()[..16]
        );
        let root = std::env::temp_dir().join(unique);
        if root.exists() {
            fs::remove_dir_all(&root).map_err(|source| AppError::Io {
                operation: "clear temp snapshot directory",
                path: root.clone(),
                source,
            })?;
        }
        fs::create_dir_all(&root).map_err(|source| AppError::Io {
            operation: "create temp snapshot directory",
            path: root.clone(),
            source,
        })?;

        for entry in &snapshot.entries {
            if entry.kind != EntryKind::File {
                continue;
            }
            if !is_relative_path(&entry.path) || entry.path.contains('\\') {
                return Err(AppError::InvalidSnapshot(format!(
                    "refusing to materialize unsafe path {:?}",
                    entry.path
                )));
            }
            let dest = root.join(&entry.path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|source| AppError::Io {
                    operation: "create parent directory",
                    path: parent.to_path_buf(),
                    source,
                })?;
            }
            fs::write(&dest, &entry.bytes).map_err(|source| AppError::Io {
                operation: "write snapshot file",
                path: dest,
                source,
            })?;
        }

        Ok(Self {
            root,
            snapshot_fingerprint,
        })
    }

    /// Returns the root directory path of the materialized snapshot.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the verified BLAKE3 fingerprint of the materialized snapshot.
    pub fn snapshot_fingerprint(&self) -> &Digest {
        &self.snapshot_fingerprint
    }
}

impl Drop for MaterializedSnapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Reads an output file produced by a provider while enforcing `max_bytes`.
///
/// # Errors
/// Returns [`AppError::BudgetExceeded`] if the file size exceeds `max_bytes`, or [`AppError::Io`].
pub fn read_bounded_file(path: &Path, max_bytes: usize) -> AppResult<Vec<u8>> {
    let meta = fs::metadata(path).map_err(|source| AppError::Io {
        operation: "stat provider output file",
        path: path.to_path_buf(),
        source,
    })?;
    if meta.len() > max_bytes as u64 {
        return Err(AppError::BudgetExceeded(format!(
            "provider output file {} ({} bytes) exceeds limit {}",
            path.display(),
            meta.len(),
            max_bytes
        )));
    }
    fs::read(path).map_err(|source| AppError::Io {
        operation: "read provider output file",
        path: path.to_path_buf(),
        source,
    })
}

fn sanitize_label(label: &str) -> String {
    label
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(24)
        .collect()
}

/// Computes a deterministic provider context fingerprint over an ordered list of segments.
pub(crate) fn provider_context_fingerprint(tag: &[u8], parts: &[&str]) -> Digest {
    let mut hasher = blake3::Hasher::new();
    hasher.update(tag);
    for part in parts {
        hasher.update(b"\0");
        hasher.update(part.as_bytes());
    }
    Digest(hasher.finalize().to_hex().to_string())
}

/// Ensures every ancestor module referenced by `child_id` exists in `modules_map`.
pub(crate) fn ensure_parent_modules(
    modules_map: &mut BTreeMap<ModuleId, ModuleRecord>,
    child_id: &ModuleId,
    language: Language,
    project: &ProjectId,
    fallback_file: &str,
) {
    let mut current = child_id.clone();
    while let Some(parent_id) = modules_map.get(&current).and_then(|m| m.parent.clone()) {
        if modules_map.contains_key(&parent_id) {
            break;
        }
        let parent_segments: Vec<String> = parent_id
            .0
            .strip_prefix(&format!("{}::", project.0))
            .unwrap_or(&parent_id.0)
            .split("::")
            .map(ToOwned::to_owned)
            .collect();
        let grandparent = if parent_segments.len() > 1 {
            Some(ModuleId(format!(
                "{}::{}",
                project.0,
                parent_segments[..parent_segments.len() - 1].join("::")
            )))
        } else {
            None
        };
        modules_map.insert(
            parent_id.clone(),
            ModuleRecord {
                id: parent_id.clone(),
                language,
                project: project.clone(),
                logical_path: parent_segments,
                parent: grandparent,
                source_files: vec![fallback_file.to_string()],
                is_test: false,
                is_generated: false,
            },
        );
        current = parent_id;
    }
}

/// Creates a synthetic [`DeclarationKind::ModuleScope`] declaration for top-level references.
pub(crate) fn make_module_scope_decl(
    mod_id: &ModuleId,
    source_path: &str,
) -> (DeclarationId, DeclarationRecord) {
    let scope_id = DeclarationId(format!("{}::<module_scope>", mod_id.0));
    let record = DeclarationRecord {
        id: scope_id.clone(),
        module: mod_id.clone(),
        kind: DeclarationKind::ModuleScope,
        name: "<module_scope>".to_string(),
        qualified_name: scope_id.0.clone(),
        owner: None,
        visibility: Visibility::Internal,
        definition: SourceSpan {
            path: source_path.to_string(),
            start: 0,
            end: 0,
            start_line: 1,
            start_col: 1,
        },
        body: None,
        exported: None,
        forwards_to: None,
        forwards_field: None,
        origin: Origin::Source,
    };
    (scope_id, record)
}
