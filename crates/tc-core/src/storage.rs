use crate::project::{Project, CURRENT_SCHEMA_VERSION};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Unsupported project schema version: {0} (max supported: {CURRENT_SCHEMA_VERSION})")]
    UnsupportedSchema(u32),
}

pub fn save_project_atomic(path: &Path, project: &Project) -> Result<(), StorageError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let bytes = serde_json::to_vec_pretty(project)?;
    let tmp_path = tmp_path_for(path);

    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }

    // On Windows, fs::rename may fail if destination exists on older filesystems; replace safely.
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp_path, path)?;
    Ok(())
}

pub fn load_project(path: &Path) -> Result<Project, StorageError> {
    let bytes = fs::read(path)?;
    let project: Project = serde_json::from_slice(&bytes)?;
    if project.schema_version > CURRENT_SCHEMA_VERSION {
        return Err(StorageError::UnsupportedSchema(project.schema_version));
    }
    Ok(project)
}

pub fn autosave_path_for(project_path: &Path) -> PathBuf {
    let fname = project_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if fname.ends_with(".autosave.json") {
        return project_path.to_path_buf();
    }
    let mut name = project_path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    name.push(".autosave.json");
    project_path.with_file_name(name)
}

pub fn write_autosave(project_path: &Path, project: &Project) -> Result<PathBuf, StorageError> {
    let backup = autosave_path_for(project_path);
    save_project_atomic(&backup, project)?;
    Ok(backup)
}

pub fn detect_newer_autosave(project_path: &Path) -> Option<PathBuf> {
    let backup = autosave_path_for(project_path);
    if !backup.exists() {
        return None;
    }
    let backup_mtime = fs::metadata(&backup).ok()?.modified().ok()?;
    let main_mtime = match fs::metadata(project_path).and_then(|m| m.modified()) {
        Ok(t) => t,
        Err(_) => return Some(backup),
    };
    if backup_mtime > main_mtime {
        Some(backup)
    } else {
        None
    }
}

fn tmp_path_for(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    name.push(".tmp");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autosave_path_for_is_idempotent() {
        let base = Path::new("projects/spain_9x16.terracraft.json");
        let first = autosave_path_for(base);
        assert_eq!(
            first,
            PathBuf::from("projects/spain_9x16.terracraft.json.autosave.json")
        );
        // Calling again on an existing .autosave.json path must not double-append.
        assert_eq!(autosave_path_for(&first), first);
        let stacked = Path::new("projects/demo.terracraft.json.autosave.json");
        assert_eq!(autosave_path_for(stacked), stacked.to_path_buf());
    }
}
