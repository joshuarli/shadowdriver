//! Maintainer-only CDP protocol code generator.
//!
//! Derived from `cdpkit_codegen` at cdpkit 0.7.2
//! (`4515e3f6fd235c6765bfbd8885516691d78b744c`). The Tokio and Reqwest
//! coupling was removed: generation is a synchronous, offline operation that
//! reads the pinned snapshot under `protocol/`, and the optional snapshot
//! refresh shells out to the system `curl` with a bounded, argument-safe
//! invocation. The emitter produces final formatting directly, so no external
//! formatter runs during generation.
//!
//! Generated bindings stay in the runtime-neutral protocol crate; ordinary
//! generation reads its pinned snapshot without network access.

mod error;
mod fetch;
mod generator;
mod ident;
mod output;
mod parser;
mod semantic;
mod snapshot;
mod update;

pub use error::{GeneratorError, UpdateError};
pub use fetch::FetchError;
pub use output::OutputError;
pub use snapshot::PROTOCOL_REVISION;
pub use update::{
    CodegenPaths, apply_snapshots, check, generate_from_files as generate, render,
    update_from_upstream as update,
};

#[cfg(test)]
mod generator_golden_tests;
#[cfg(test)]
mod generator_identifier_tests;
#[cfg(test)]
mod generator_semantic_tests;
#[cfg(test)]
mod test_support;
