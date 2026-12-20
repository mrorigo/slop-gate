// Rust guideline compliant 2026-12-20
//! Host-side semantic fact collection, SCIP importing, and native provider adapters.

pub mod host;
pub mod providers;
pub mod scip;

#[cfg(test)]
mod tests;

pub use host::{
    CommandOutput, CommandSpec, ExecutionTrustMode, HostCommandRunner, HostLimits,
    MaterializedSnapshot, SemanticProvider, SemanticRequest, SystemCommandRunner,
};
pub use providers::{
    PyreflyConfig, PyreflyScipProvider, RustAnalyzerConfig, RustAnalyzerScipProvider,
    SystemTsrsSessionFactory, TsrsApiSession, TsrsConfig, TsrsProjectInfo, TsrsProvider,
    TsrsSessionFactory, TsrsSymbolInfo,
};
pub use scip::{
    DecodedScipDocument, DecodedScipIndex, DecodedScipOccurrence, DecodedScipRelationship,
    DecodedScipSymbol, ScipImportLimits, ScipPositionEncoding, ScipProvenanceEnvelope,
    decode_scip_index, import_scip_bytes, normalize_decoded_scip,
};
