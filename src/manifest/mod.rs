//! Portable Reality Manifest schema, validation, export, import, and discovery.

mod clone;
mod commit;
mod discovery;
mod export;
mod import;
mod paths;
mod prepare;
mod schema;
mod validation;

pub use clone::clone_reality;
pub use discovery::{discover_manifest_path, MANIFEST_FILE_NAME};
pub use export::export_reality;
pub use import::create_from_manifest;
pub use schema::{PortableManifest, PortableRule, PortableSkill, PortableSubagent};
