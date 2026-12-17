use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::{app, validation, xdg};

/// A file to install, or a stale file to remove after a backend switch.
pub enum Replacement {
    Copy { target: PathBuf, source: PathBuf },
    Bytes { target: PathBuf, content: Vec<u8> },
    Delete { target: PathBuf },
}

impl Replacement {
    fn target(&self) -> &Path {
        match self {
            Self::Copy { target, .. } | Self::Bytes { target, .. } | Self::Delete { target } => {
                target
            }
        }
    }

    fn has_stage(&self) -> bool {
        !matches!(self, Self::Delete { .. })
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum Phase {
    Preparing,
    Committing,
    Complete,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    target: PathBuf,
    stage: Option<PathBuf>,
    backup: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    phase: Phase,
    entries: Vec<Entry>,
}

/// Holds the process-wide lock while pending updates are recovered and the CLI runs.
pub struct TransactionLock {
    _file: File,
}

/// Takes the update lock and recovers interrupted updates before reading app metadata.
/// Read-only commands do not create the Deskify data directory on a fresh setup.
pub fn lock_and_recover(create_if_missing: bool) -> Result<Option<TransactionLock>> {
    let data_dir = xdg::deskify_data_dir()?;
    if !data_dir.exists() {
        if !create_if_missing {
            return Ok(None);
        }
        fs::create_dir_all(&data_dir).context("Failed to create Deskify data directory")?;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data_dir.join(".transaction.lock"))
        .context("Failed to open update lock")?;
    file.lock().context("Failed to acquire update lock")?;

    let transactions = data_dir.join("transactions");
    if transactions.exists() {
        for entry in fs::read_dir(&transactions).context("Failed to read update journals")? {
            let path = entry?.path();
            if !fs::symlink_metadata(&path)?.file_type().is_dir() {
                return Err(anyhow!("Unexpected update journal path {}", path.display()));
            }
            validate_recovery_journal(&path)?;
            recover_journal(&path)
                .with_context(|| format!("Failed to recover update at {}", path.display()))?;
        }
    }
    Ok(Some(TransactionLock { _file: file }))
}

/// Stages all replacement files beside their targets, then commits with a
/// persistent journal. An interrupted commit is rolled back on the next CLI run.
pub fn apply(id: &str, replacements: Vec<Replacement>) -> Result<()> {
    validation::validate_remove_id(id)?;
    let root = xdg::deskify_data_dir()?.join("transactions");
    fs::create_dir_all(&root).context("Failed to create transaction directory")?;
    let mut transaction = Transaction::new(&root, id, replacements)?;
    if let Err(err) = transaction.prepare() {
        let _ = recover_journal(&transaction.journal);
        return Err(err);
    }
    transaction.manifest.phase = Phase::Committing;
    write_manifest(&transaction.journal, &transaction.manifest)?;

    for entry in &transaction.manifest.entries {
        if let Err(err) = commit_entry(entry) {
            return match recover_journal(&transaction.journal) {
                Ok(()) => Err(err.context("Previous app files were restored")),
                Err(rollback_err) => Err(err.context(format!(
                    "Rollback also failed ({rollback_err:#}); journal kept at {}",
                    transaction.journal.display()
                ))),
            };
        }
    }

    transaction.manifest.phase = Phase::Complete;
    write_manifest(&transaction.journal, &transaction.manifest)?;
    cleanup_journal(&transaction.journal, &transaction.manifest)
}

struct Transaction {
    journal: PathBuf,
    manifest: Manifest,
    replacements: Vec<Replacement>,
}

impl Transaction {
    fn new(root: &Path, id: &str, replacements: Vec<Replacement>) -> Result<Self> {
        let journal = root.join(id);
        let mut seen = HashSet::new();
        let mut entries = Vec::with_capacity(replacements.len());
        for (index, replacement) in replacements.iter().enumerate() {
            let target = replacement.target();
            if !seen.insert(target.to_path_buf()) {
                return Err(anyhow!("Duplicate update target {}", target.display()));
            }
            let parent = target.parent().context("Update target has no parent")?;
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create {}", parent.display()))?;
            let backup = match fs::symlink_metadata(target) {
                Ok(meta) if meta.file_type().is_file() => {
                    Some(journal.join(format!("backup-{index}")))
                }
                Ok(_) => return Err(anyhow!("Refusing non-regular target {}", target.display())),
                Err(err) if err.kind() == ErrorKind::NotFound => None,
                Err(err) => {
                    return Err(err).with_context(|| format!("Inspecting {}", target.display()));
                }
            };
            let stage = replacement
                .has_stage()
                .then(|| parent.join(format!(".deskify-{id}-{index}.stage")));
            if let Some(stage) = &stage {
                match fs::symlink_metadata(stage) {
                    Ok(_) => {
                        return Err(anyhow!("Staging path already exists: {}", stage.display()));
                    }
                    Err(err) if err.kind() == ErrorKind::NotFound => {}
                    Err(err) => {
                        return Err(err).with_context(|| format!("Inspecting {}", stage.display()));
                    }
                }
            }
            entries.push(Entry {
                target: target.to_path_buf(),
                stage,
                backup,
            });
        }
        let manifest = Manifest {
            phase: Phase::Preparing,
            entries,
        };
        fs::create_dir(&journal)
            .with_context(|| format!("Update journal already exists: {}", journal.display()))?;
        sync_dir(root)?;
        write_manifest(&journal, &manifest)?;
        Ok(Self {
            journal,
            manifest,
            replacements,
        })
    }

    fn prepare(&mut self) -> Result<()> {
        for (replacement, entry) in self.replacements.iter().zip(&self.manifest.entries) {
            if let Some(backup) = &entry.backup {
                fs::copy(&entry.target, backup)
                    .with_context(|| format!("Backing up {}", entry.target.display()))?;
                File::open(backup)?.sync_all()?;
            }
            if let Some(stage) = &entry.stage {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(stage)
                    .with_context(|| format!("Staging {}", stage.display()))?;
                match replacement {
                    Replacement::Copy { source, .. } => {
                        let mut input = File::open(source)
                            .with_context(|| format!("Reading {}", source.display()))?;
                        io::copy(&mut input, &mut file)?;
                        file.set_permissions(input.metadata()?.permissions())?;
                    }
                    Replacement::Bytes { content, .. } => {
                        file.write_all(content)?;
                        file.set_permissions(fs::Permissions::from_mode(0o644))?;
                    }
                    Replacement::Delete { .. } => unreachable!(),
                }
                file.sync_all()?;
                sync_dir(stage.parent().unwrap())?;
            }
        }
        sync_dir(&self.journal)
    }
}

fn write_manifest(journal: &Path, manifest: &Manifest) -> Result<()> {
    let temporary = journal.join("manifest.new");
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temporary)?;
    serde_json::to_writer(&mut file, manifest)?;
    file.sync_all()?;
    fs::rename(&temporary, journal.join("manifest.json"))?;
    sync_dir(journal)
}

fn sync_dir(path: &Path) -> Result<()> {
    File::open(path)?
        .sync_all()
        .with_context(|| format!("Syncing {}", path.display()))
}

fn commit_entry(entry: &Entry) -> Result<()> {
    if let Some(stage) = &entry.stage {
        fs::rename(stage, &entry.target)
            .with_context(|| format!("Replacing {}", entry.target.display()))?;
    } else {
        match fs::remove_file(&entry.target) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => {
                return Err(err).with_context(|| format!("Removing {}", entry.target.display()));
            }
        }
    }
    sync_dir(entry.target.parent().unwrap())
}

fn recover_journal(journal: &Path) -> Result<()> {
    let manifest_path = journal.join("manifest.json");
    if !manifest_path.exists() {
        fs::remove_dir_all(journal)
            .with_context(|| format!("Removing incomplete journal {}", journal.display()))?;
        return Ok(());
    }
    let mut manifest: Manifest = serde_json::from_slice(&fs::read(&manifest_path)?)
        .with_context(|| format!("Reading {}", manifest_path.display()))?;
    if matches!(manifest.phase, Phase::Committing) {
        eprintln!("Recovering interrupted update from {}", journal.display());
        for (index, entry) in manifest.entries.iter().enumerate().rev() {
            restore_entry(journal, index, entry)?;
        }
        manifest.phase = Phase::Complete;
        write_manifest(journal, &manifest)?;
    }
    cleanup_journal(journal, &manifest)
}

fn validate_recovery_journal(journal: &Path) -> Result<()> {
    let id = journal
        .file_name()
        .and_then(|name| name.to_str())
        .context("Invalid update journal name")?;
    validation::validate_remove_id(id)?;
    let manifest_path = journal.join("manifest.json");
    if !manifest_path.exists() {
        return Ok(());
    }
    let manifest: Manifest = serde_json::from_slice(&fs::read(manifest_path)?)?;
    let paths = xdg::desktop_paths(id)?;
    let allowed = [
        paths.binary,
        paths.icon,
        app::app_config_path(id)?,
        paths.desktop_file,
    ];
    if manifest.entries.len() != allowed.len() {
        return Err(anyhow!("Unexpected update journal entries for '{id}'"));
    }
    for (index, (entry, expected)) in manifest.entries.iter().zip(allowed.iter()).enumerate() {
        if entry.target != *expected
            || (index > 0 && entry.stage.is_none())
            || entry
                .backup
                .as_ref()
                .is_some_and(|path| path != &journal.join(format!("backup-{index}")))
            || entry.stage.as_ref().is_some_and(|path| {
                path != &expected
                    .parent()
                    .unwrap()
                    .join(format!(".deskify-{id}-{index}.stage"))
            })
        {
            return Err(anyhow!("Invalid update journal entry for '{id}'"));
        }
    }
    Ok(())
}

fn restore_entry(journal: &Path, index: usize, entry: &Entry) -> Result<()> {
    if let Some(backup) = &entry.backup {
        let restore = entry
            .target
            .parent()
            .unwrap()
            .join(format!(".deskify-recover-{index}.stage"));
        match fs::remove_file(&restore) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(err).with_context(|| format!("Clearing {}", restore.display())),
        }
        let mut input = File::open(backup)
            .with_context(|| format!("Reading backup in {}", journal.display()))?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&restore)?;
        io::copy(&mut input, &mut output)?;
        output.set_permissions(input.metadata()?.permissions())?;
        output.sync_all()?;
        fs::rename(&restore, &entry.target)?;
    } else {
        match fs::remove_file(&entry.target) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => {
                return Err(err).with_context(|| format!("Removing {}", entry.target.display()));
            }
        }
    }
    sync_dir(entry.target.parent().unwrap())
}

fn cleanup_journal(journal: &Path, manifest: &Manifest) -> Result<()> {
    for entry in &manifest.entries {
        if let Some(stage) = &entry.stage {
            match fs::remove_file(stage) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(err).with_context(|| format!("Removing {}", stage.display()));
                }
            }
        }
    }
    fs::remove_dir_all(journal).with_context(|| format!("Removing journal {}", journal.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_commit_restores_original_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("transactions");
        fs::create_dir(&root).unwrap();
        let target = temp.path().join("app.desktop");
        let created = temp.path().join("icon.png");
        fs::write(&target, "original").unwrap();
        let mut transaction = Transaction::new(
            &root,
            "example",
            vec![
                Replacement::Bytes {
                    target: target.clone(),
                    content: b"replacement".to_vec(),
                },
                Replacement::Bytes {
                    target: created.clone(),
                    content: b"new icon".to_vec(),
                },
            ],
        )
        .unwrap();
        transaction.prepare().unwrap();
        transaction.manifest.phase = Phase::Committing;
        write_manifest(&transaction.journal, &transaction.manifest).unwrap();
        commit_entry(&transaction.manifest.entries[0]).unwrap();
        drop(transaction);

        recover_journal(&root.join("example")).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        assert!(!created.exists());
        assert!(!root.join("example").exists());
    }

    #[test]
    fn interrupted_preparation_discards_stages_without_changing_app() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("transactions");
        fs::create_dir(&root).unwrap();
        let target = temp.path().join("app.desktop");
        fs::write(&target, "original").unwrap();
        let mut transaction = Transaction::new(
            &root,
            "example",
            vec![Replacement::Bytes {
                target: target.clone(),
                content: b"replacement".to_vec(),
            }],
        )
        .unwrap();
        transaction.prepare().unwrap();
        let stage = transaction.manifest.entries[0].stage.clone().unwrap();
        drop(transaction);

        recover_journal(&root.join("example")).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        assert!(!stage.exists());
    }

    #[test]
    fn completed_commit_keeps_new_files_during_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("transactions");
        fs::create_dir(&root).unwrap();
        let target = temp.path().join("app.desktop");
        fs::write(&target, "original").unwrap();
        let mut transaction = Transaction::new(
            &root,
            "example",
            vec![Replacement::Bytes {
                target: target.clone(),
                content: b"replacement".to_vec(),
            }],
        )
        .unwrap();
        transaction.prepare().unwrap();
        transaction.manifest.phase = Phase::Committing;
        write_manifest(&transaction.journal, &transaction.manifest).unwrap();
        commit_entry(&transaction.manifest.entries[0]).unwrap();
        transaction.manifest.phase = Phase::Complete;
        write_manifest(&transaction.journal, &transaction.manifest).unwrap();
        drop(transaction);

        recover_journal(&root.join("example")).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "replacement");
    }
}
