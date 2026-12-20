// Rust guideline compliant 2026-12-20
//! Rust semantic provider backed by `rust-analyzer scip` inside an isolated execution boundary.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::architecture::{Capability, Digest, Language, ProviderDescriptor, SemanticFactBundle};
use crate::error::{AppError, AppResult};
use crate::semantic::host::{
    CommandSpec, ExecutionTrustMode, HostCommandRunner, MaterializedSnapshot, SemanticProvider,
    SemanticRequest, SystemCommandRunner, read_bounded_file,
};
use crate::semantic::scip::{ScipImportLimits, ScipProvenanceEnvelope, import_scip_bytes};

/// Configuration for [`RustAnalyzerScipProvider`].
#[derive(Debug, Clone)]
pub struct RustAnalyzerConfig {
    /// Trusted path to the pinned `rust-analyzer` executable.
    pub executable: PathBuf,
    /// Pinned `rust-analyzer` version string.
    pub version: String,
    /// Optional binary digest for provenance.
    pub build_digest: Option<Digest>,
    /// Optional worker thread cap passed via `--num-threads`.
    pub num_threads: Option<usize>,
    /// SCIP import limits.
    pub scip_limits: ScipImportLimits,
}

/// Host semantic provider invoking `rust-analyzer scip`.
///
/// Because `rust-analyzer scip` may execute Cargo build scripts and proc macros even when
/// disabled in JSON config, this provider refuses to execute in [`ExecutionTrustMode::Restricted`]
/// and requires [`ExecutionTrustMode::IsolatedSandbox`].
#[derive(Debug, Clone)]
pub struct RustAnalyzerScipProvider<R = SystemCommandRunner> {
    config: RustAnalyzerConfig,
    runner: R,
}

impl RustAnalyzerScipProvider<SystemCommandRunner> {
    /// Creates a provider using the system process runner.
    pub fn new(config: RustAnalyzerConfig) -> Self {
        Self {
            config,
            runner: SystemCommandRunner,
        }
    }
}

impl<R: HostCommandRunner> RustAnalyzerScipProvider<R> {
    /// Creates a provider with a caller-injected [`HostCommandRunner`] for testing.
    pub fn with_runner(config: RustAnalyzerConfig, runner: R) -> Self {
        Self { config, runner }
    }

    fn context_fingerprint(&self, request: &SemanticRequest) -> Digest {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"rust-analyzer-scip-v1\0");
        hasher.update(self.config.version.as_bytes());
        hasher.update(b"\0");
        hasher.update(request.context.0.as_bytes());
        Digest(hasher.finalize().to_hex().to_string())
    }
}

impl<R: HostCommandRunner> SemanticProvider for RustAnalyzerScipProvider<R> {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            name: "rust-analyzer".to_string(),
            version: self.config.version.clone(),
            build_digest: self.config.build_digest.clone(),
            languages: BTreeSet::from([Language::Rust]),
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
        if request.trust_mode != ExecutionTrustMode::IsolatedSandbox {
            return Err(AppError::UnsupportedRequiredInput(
                "rust-analyzer scip requires ExecutionTrustMode::IsolatedSandbox because it may execute build.rs/proc macros; run inside an isolated sandbox or import trusted SCIP facts"
                    .to_string(),
            ));
        }

        let materialized = MaterializedSnapshot::create(&request.snapshot, "ra-scip")?;
        let out_file = std::env::temp_dir().join(format!(
            "slop-gate-ra-{}-{}.scip",
            std::process::id(),
            &materialized.snapshot_fingerprint().as_str()[..16]
        ));
        let _ = fs::remove_file(&out_file);

        let mut args = vec![
            "scip".to_string(),
            ".".to_string(),
            "--output".to_string(),
            out_file.to_string_lossy().into_owned(),
            "--exclude-vendored-libraries".to_string(),
        ];
        if let Some(threads) = self.config.num_threads {
            args.push("--num-threads".to_string());
            args.push(threads.to_string());
        }

        let spec = CommandSpec {
            executable: self.config.executable.clone(),
            args,
            cwd: materialized.root().to_path_buf(),
            env: BTreeMap::new(),
            scrub_env: true,
        };

        let output = self.runner.run(&spec, &request.limits, cancellation)?;
        if output.exit_code != Some(0) {
            let _ = fs::remove_file(&out_file);
            let stderr_preview = String::from_utf8_lossy(&output.stderr);
            return Err(AppError::invalid(
                "rust-analyzer scip",
                format!(
                    "exited with {:?}: {}",
                    output.exit_code,
                    stderr_preview.chars().take(512).collect::<String>()
                ),
            ));
        }

        let scip_bytes = read_bounded_file(&out_file, request.limits.max_output_file_bytes);
        let _ = fs::remove_file(&out_file);
        let scip_bytes = scip_bytes?;

        let envelope = ScipProvenanceEnvelope {
            language: Language::Rust,
            project: request.project.clone(),
            context: request.context.clone(),
            context_fingerprint: self.context_fingerprint(request),
            provider_name: Some("rust-analyzer".to_string()),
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
