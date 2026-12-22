//! Host-tool resolution and controlled-`PATH` helpers for hermetic process tests.
//!
//! Tests that exercise subprocesses which shell out to standard tools resolve those tools
//! from the host at setup, fail clearly when one is missing, and expose only symlinks in a
//! private tool directory so child processes never inherit the ambient `PATH`.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

/// Locate an executable named `name` on the host `PATH`.
pub fn find_host_tool(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| {
            candidate.is_file()
                && fs::metadata(candidate)
                    .map(|meta| meta.permissions().mode() & 0o111 != 0)
                    .unwrap_or(false)
        })
}

/// Resolve every required host tool or fail clearly before a test runs.
pub fn resolve_required_tools(names: &[&str], test_surface: &str) -> BTreeMap<String, PathBuf> {
    let mut tools = BTreeMap::new();
    let mut missing = Vec::new();
    for name in names {
        match find_host_tool(name) {
            Some(path) => {
                tools.insert((*name).to_string(), path);
            }
            None => missing.push((*name).to_string()),
        }
    }
    assert!(
        missing.is_empty(),
        "{test_surface} tests require standard host tools on PATH but could not find: {}",
        missing.join(", ")
    );
    tools
}

/// Create a fresh tool directory containing symlinks to the resolved host tools.
pub fn create_tool_directory(dir: &Path, tools: &BTreeMap<String, PathBuf>) -> PathBuf {
    if dir.exists() {
        fs::remove_dir_all(dir).expect("reset controlled tools directory");
    }
    fs::create_dir_all(dir).expect("create controlled tools directory");
    for (name, tool_path) in tools {
        symlink(tool_path, dir.join(name)).expect("link host tool into controlled PATH");
    }
    dir.to_path_buf()
}
