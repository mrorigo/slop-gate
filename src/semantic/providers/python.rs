// Rust guideline compliant 2026-12-20
//! Python semantic provider backed by Meta's Rust-native Pyrefly SCIP exporter.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::architecture::{Capability, Digest, Language, ProviderDescriptor, SemanticFactBundle};
use crate::error::{AppError, AppResult};
use crate::semantic::host::{
    CommandSpec, HostCommandRunner, MaterializedSnapshot, SemanticProvider, SemanticRequest,
    SystemCommandRunner, read_bounded_file,
};
use crate::semantic::scip::{ScipImportLimits, ScipProvenanceEnvelope, import_scip_bytes};

/// Configuration for [`PyreflyScipProvider`].
#[derive(Debug, Clone)]
pub struct PyreflyConfig {
    /// Trusted path to the pinned `pyrefly` executable.
    pub executable: PathBuf,
    /// Pinned `pyrefly` version string.
    pub version: String,
    /// Optional binary digest for provenance.
    pub build_digest: Option<Digest>,
    /// Explicit Python version (e.g. `"3.12"`), passed via `--python-version`.
    pub python_version: String,
    /// Explicit Python platform (e.g. `"linux"` or `"darwin"`), passed via `--python-platform`.
    pub python_platform: String,
    /// Optional read-only site-packages directories passed via `--site-packages-path`.
    pub site_packages_paths: Vec<PathBuf>,
    /// Optional worker thread cap passed via `--threads`.
    pub threads: Option<usize>,
    /// SCIP import limits.
    pub scip_limits: ScipImportLimits,
}

/// Host semantic provider invoking `pyrefly check --skip-interpreter-query --report-scip`.
///
/// Safe in [`crate::semantic::host::ExecutionTrustMode::Restricted`] because interpreter querying
/// is disabled and candidate Python modules are never imported or executed.
#[derive(Debug, Clone)]
pub struct PyreflyScipProvider<R = SystemCommandRunner> {
    config: PyreflyConfig,
    runner: R,
}

impl PyreflyScipProvider<SystemCommandRunner> {
    /// Creates a provider using the system process runner.
    pub fn new(config: PyreflyConfig) -> Self {
        Self {
            config,
            runner: SystemCommandRunner,
        }
    }
}

impl<R: HostCommandRunner> PyreflyScipProvider<R> {
    /// Creates a provider with a caller-injected [`HostCommandRunner`] for testing.
    pub fn with_runner(config: PyreflyConfig, runner: R) -> Self {
        Self { config, runner }
    }

    fn context_fingerprint(&self, request: &SemanticRequest) -> Digest {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"pyrefly-scip-v1\0");
        hasher.update(self.config.version.as_bytes());
        hasher.update(b"\0");
        hasher.update(self.config.python_version.as_bytes());
        hasher.update(b"\0");
        hasher.update(self.config.python_platform.as_bytes());
        hasher.update(b"\0");
        hasher.update(request.context.0.as_bytes());
        Digest(hasher.finalize().to_hex().to_string())
    }
}

impl<R: HostCommandRunner> SemanticProvider for PyreflyScipProvider<R> {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            name: "pyrefly".to_string(),
            version: self.config.version.clone(),
            build_digest: self.config.build_digest.clone(),
            languages: BTreeSet::from([Language::Python]),
            capabilities: BTreeSet::from([
                Capability::ModuleResolution,
                Capability::DeclarationResolution,
                Capability::MemberResolution,
            ]),
        }
    }

    fn collect(
        &self,
        request: &SemanticRequest,
        cancellation: &AtomicBool,
    ) -> AppResult<SemanticFactBundle> {
        let materialized = MaterializedSnapshot::create(&request.snapshot, "pyrefly-scip")?;
        let out_file = std::env::temp_dir().join(format!(
            "slop-gate-pyrefly-{}-{}.scip",
            std::process::id(),
            &materialized.snapshot_fingerprint().as_str()[..16]
        ));
        let _ = fs::remove_file(&out_file);

        let mut args = vec![
            "check".to_string(),
            "--skip-interpreter-query".to_string(),
            "--python-version".to_string(),
            self.config.python_version.clone(),
            "--python-platform".to_string(),
            self.config.python_platform.clone(),
            "--report-scip".to_string(),
            out_file.to_string_lossy().into_owned(),
            "--report-scip-project-name".to_string(),
            request.project.0.clone(),
        ];
        if let Some(threads) = self.config.threads {
            args.push("--threads".to_string());
            args.push(threads.to_string());
        }
        for sp in &self.config.site_packages_paths {
            args.push("--site-packages-path".to_string());
            args.push(sp.to_string_lossy().into_owned());
        }
        args.push(".".to_string());

        let spec = CommandSpec {
            executable: self.config.executable.clone(),
            args,
            cwd: materialized.root().to_path_buf(),
            env: BTreeMap::new(),
            scrub_env: true,
        };

        let output = self.runner.run(&spec, &request.limits, cancellation)?;

        // Pyrefly may exit nonzero when the project has type errors while still emitting a
        // valid SCIP index. Distinguish valid output from operational failure by checking
        // the presence, non-emptiness, and validity of the SCIP artifact.
        if !out_file.exists() {
            let stderr_preview = String::from_utf8_lossy(&output.stderr);
            return Err(AppError::invalid(
                "pyrefly scip",
                format!(
                    "did not produce SCIP output (exit {:?}): {}",
                    output.exit_code,
                    stderr_preview.chars().take(512).collect::<String>()
                ),
            ));
        }

        let scip_bytes = read_bounded_file(&out_file, request.limits.max_output_file_bytes);
        let _ = fs::remove_file(&out_file);
        let scip_bytes = scip_bytes?;

        if scip_bytes.is_empty() {
            return Err(AppError::invalid(
                "pyrefly scip",
                format!("produced empty SCIP file (exit {:?})", output.exit_code),
            ));
        }

        let envelope = ScipProvenanceEnvelope {
            language: Language::Python,
            project: request.project.clone(),
            context: request.context.clone(),
            context_fingerprint: self.context_fingerprint(request),
            provider_name: Some("pyrefly".to_string()),
            provider_version: Some(self.config.version.clone()),
            provider_build_digest: self.config.build_digest.clone(),
        };

        import_scip_bytes(
            &scip_bytes,
            &request.snapshot,
            &envelope,
            &self.config.scip_limits,
        )
    }
}
