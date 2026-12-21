use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::domain::write_atomic;

/// Filesystem transaction for Skill Store artifacts created while preparing a manifest.
///
/// Existing files and directories touched by the transaction are backed up and restored on
/// rollback; newly created paths are removed. On success [`StoreTxn::commit`] drops the
/// backups and keeps the staged artifacts.
pub(crate) struct StoreTxn {
    state: RefCell<StoreTxnState>,
}

struct StoreTxnState {
    entries: Vec<TxnEntry>,
    backup_root: Option<PathBuf>,
    backup_counter: usize,
    finished: bool,
}

struct TxnEntry {
    path: PathBuf,
    backup: Backup,
}

enum Backup {
    Absent,
    File(Vec<u8>),
    Symlink(PathBuf),
    Dir(PathBuf),
}

impl StoreTxn {
    pub(crate) fn new() -> Self {
        Self {
            state: RefCell::new(StoreTxnState {
                entries: Vec::new(),
                backup_root: None,
                backup_counter: 0,
                finished: false,
            }),
        }
    }

    /// Record the pre-transaction state of `path` before mutating it.
    ///
    /// If `path` does not exist, the highest missing ancestor is recorded as absent so that
    /// rollback removes the whole newly created subtree.
    pub(crate) fn guard_path(&self, path: &Path) -> Result<()> {
        let mut state = self.state.borrow_mut();
        if state.finished {
            return Ok(());
        }
        if state.entries.iter().any(|entry| {
            entry.path == path
                || (matches!(entry.backup, Backup::Absent) && path.starts_with(&entry.path))
        }) {
            return Ok(());
        }

        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(path)
                    .with_context(|| format!("failed to read symlink {}", path.display()))?;
                state.entries.push(TxnEntry {
                    path: path.to_path_buf(),
                    backup: Backup::Symlink(target),
                });
            }
            Ok(meta) if meta.is_dir() => {
                let backup_root = ensure_backup_root(&mut state)?;
                state.backup_counter += 1;
                let backup = backup_root.join(format!("dir-{}", state.backup_counter));
                copy_dir_all(path, &backup)
                    .with_context(|| format!("failed to back up directory {}", path.display()))?;
                state.entries.push(TxnEntry {
                    path: path.to_path_buf(),
                    backup: Backup::Dir(backup),
                });
            }
            Ok(_) => {
                let bytes = fs::read(path)
                    .with_context(|| format!("failed to back up file {}", path.display()))?;
                state.entries.push(TxnEntry {
                    path: path.to_path_buf(),
                    backup: Backup::File(bytes),
                });
            }
            Err(_) => {
                let mut missing = path.to_path_buf();
                while let Some(parent) = missing.parent() {
                    if parent.as_os_str().is_empty() || fs::symlink_metadata(parent).is_ok() {
                        break;
                    }
                    missing = parent.to_path_buf();
                }
                state.entries.push(TxnEntry {
                    path: missing,
                    backup: Backup::Absent,
                });
            }
        }
        Ok(())
    }

    /// Atomically write `bytes` to `path`, guarding the previous contents first.
    pub(crate) fn write_atomic(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        self.guard_path(path)?;
        write_atomic(path, bytes)
    }

    /// Keep all staged artifacts and discard rollback backups.
    pub(crate) fn commit(&self) {
        let mut state = self.state.borrow_mut();
        if state.finished {
            return;
        }
        state.finished = true;
        state.entries.clear();
        let backup_root = state.backup_root.take();
        drop(state);
        if let Some(root) = backup_root {
            let _ = fs::remove_dir_all(root);
        }
    }

    /// Restore all guarded paths to their pre-transaction state.
    pub(crate) fn rollback(&self) {
        let mut state = self.state.borrow_mut();
        if state.finished {
            return;
        }
        state.finished = true;
        let entries = std::mem::take(&mut state.entries);
        let backup_root = state.backup_root.take();
        drop(state);

        for entry in entries.into_iter().rev() {
            let _ = restore_entry(entry);
        }
        if let Some(root) = backup_root {
            let _ = fs::remove_dir_all(root);
        }
    }
}

impl Drop for StoreTxn {
    fn drop(&mut self) {
        self.rollback();
    }
}

fn ensure_backup_root(state: &mut StoreTxnState) -> Result<PathBuf> {
    if let Some(root) = &state.backup_root {
        return Ok(root.clone());
    }
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("rlt-store-txn-{pid}-{nanos}"));
    fs::create_dir_all(&root).with_context(|| {
        format!(
            "failed to create store transaction backup {}",
            root.display()
        )
    })?;
    state.backup_root = Some(root.clone());
    Ok(root)
}

fn restore_entry(entry: TxnEntry) -> Result<()> {
    match entry.backup {
        Backup::Absent => remove_path_if_exists(&entry.path),
        Backup::File(bytes) => write_atomic(&entry.path, &bytes),
        Backup::Symlink(target) => {
            remove_path_if_exists(&entry.path)?;
            if let Some(parent) = entry.path.parent() {
                fs::create_dir_all(parent).with_context(|| {
                    format!("failed to restore parent directory {}", parent.display())
                })?;
            }
            create_symlink(&target, &entry.path)
        }
        Backup::Dir(backup) => {
            remove_path_if_exists(&entry.path)?;
            copy_dir_all(&backup, &entry.path)
        }
    }
}

fn remove_path_if_exists(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => fs::remove_dir_all(path)
            .with_context(|| format!("failed to remove directory {}", path.display())),
        Ok(_) => fs::remove_file(path)
            .with_context(|| format!("failed to remove file {}", path.display())),
        Err(_) => Ok(()),
    }
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)
        .with_context(|| format!("failed to create directory {}", dst.display()))?;
    for entry in
        fs::read_dir(src).with_context(|| format!("failed to read directory {}", src.display()))?
    {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_dir_all(&src_path, &dst_path)?;
        } else if file_type.is_symlink() {
            let target = fs::read_link(&src_path)?;
            create_symlink(&target, &dst_path)?;
        } else if file_type.is_file() {
            fs::copy(&src_path, &dst_path).with_context(|| {
                format!(
                    "failed to copy {} to {}",
                    src_path.display(),
                    dst_path.display()
                )
            })?;
        }
    }
    Ok(())
}

fn create_symlink(target: &Path, path: &Path) -> Result<()> {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path)
        .with_context(|| format!("failed to create symlink {}", path.display()))?;
    #[cfg(not(unix))]
    {
        if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, path)
                .with_context(|| format!("failed to create symlink {}", path.display()))?;
        } else {
            std::os::windows::fs::symlink_file(target, path)
                .with_context(|| format!("failed to create symlink {}", path.display()))?;
        }
    }
    Ok(())
}
