//! Git transactional snapshots for gated actions.
//!
//! Before any gated action, we create a snapshot (a branch at HEAD that
//! captures the full working state including uncommitted changes). If the
//! action fails any gate, we rollback to the snapshot. If it passes, we
//! clean up the snapshot branch.

use chrono::Utc;
use git2::{BranchType, Repository, Signature};
use std::path::Path;
use thiserror::Error;
use tracing::{debug, info};

const SNAPSHOT_PREFIX: &str = "intent-gate/snapshot-";

#[derive(Error, Debug)]
pub enum SnapshotError {
    #[error("not a git repository: '{path}'")]
    NotARepo { path: String },

    #[error("git operation failed: {message}")]
    GitError {
        message: String,
        #[source]
        source: git2::Error,
    },

    #[error("snapshot '{id}' not found")]
    NotFound { id: String },

    #[error("snapshot operation failed: {message}")]
    OperationError { message: String },
}

impl From<git2::Error> for SnapshotError {
    fn from(e: git2::Error) -> Self {
        SnapshotError::GitError {
            message: e.message().to_string(),
            source: e,
        }
    }
}

/// Identifies a snapshot by its branch name.
#[derive(Debug, Clone)]
pub struct SnapshotId(pub String);

impl std::fmt::Display for SnapshotId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Manages git snapshots for transactional execution.
pub struct SnapshotManager {
    repo: Repository,
}

impl std::fmt::Debug for SnapshotManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnapshotManager")
            .field("repo_path", &self.repo.path())
            .finish()
    }
}

impl SnapshotManager {
    /// Open a repository, discovering the root from the given path.
    pub fn open(path: &Path) -> Result<Self, SnapshotError> {
        let repo = Repository::discover(path).map_err(|_| SnapshotError::NotARepo {
            path: path.display().to_string(),
        })?;
        Ok(Self { repo })
    }

    /// Create a snapshot capturing the current state (including uncommitted changes).
    /// Returns a SnapshotId that can be used to rollback or commit.
    pub fn create(&self) -> Result<SnapshotId, SnapshotError> {
        let timestamp = Utc::now().format("%Y%m%d-%H%M%S");
        let branch_name = format!("{SNAPSHOT_PREFIX}{timestamp}");

        let head_commit =
            self.repo
                .head()?
                .peel_to_commit()
                .map_err(|e| SnapshotError::GitError {
                    message: "failed to resolve HEAD to commit".into(),
                    source: e,
                })?;

        // Create the snapshot branch at HEAD
        self.repo.branch(&branch_name, &head_commit, false)?;
        info!("created snapshot branch: {branch_name}");

        // If there are uncommitted changes, capture them in a temp commit on the snapshot branch
        if self.has_changes()? {
            debug!("working directory has changes, capturing in snapshot");
            self.capture_dirty_state(&branch_name)?;
        }

        Ok(SnapshotId(branch_name))
    }

    /// Rollback to a snapshot: hard reset to the snapshot branch's tip.
    pub fn rollback(&self, id: &SnapshotId) -> Result<(), SnapshotError> {
        let branch = self
            .repo
            .find_branch(&id.0, BranchType::Local)
            .map_err(|_| SnapshotError::NotFound { id: id.0.clone() })?;

        let commit = branch.get().peel_to_commit()?;
        let obj = commit.as_object();

        // Hard reset: HEAD, index, and working dir all match the snapshot
        self.repo
            .reset(obj, git2::ResetType::Hard, None)
            .map_err(|e| SnapshotError::GitError {
                message: format!("failed to reset to snapshot '{}'", id.0),
                source: e,
            })?;

        info!("rolled back to snapshot: {}", id.0);

        // Clean up the snapshot branch
        self.delete_branch(&id.0)?;

        Ok(())
    }

    /// Commit (clean up) a snapshot after successful execution.
    /// The snapshot branch is no longer needed.
    pub fn commit(&self, id: &SnapshotId) -> Result<(), SnapshotError> {
        self.delete_branch(&id.0)?;
        info!("cleaned up snapshot: {}", id.0);
        Ok(())
    }

    /// List all existing snapshot branches.
    pub fn list(&self) -> Result<Vec<SnapshotId>, SnapshotError> {
        let branches = self.repo.branches(Some(BranchType::Local))?;
        let mut snapshots = Vec::new();
        for branch_result in branches {
            let (branch, _) = branch_result?;
            if let Some(name) = branch.name()?
                && name.starts_with(SNAPSHOT_PREFIX)
            {
                snapshots.push(SnapshotId(name.to_string()));
            }
        }
        Ok(snapshots)
    }

    /// Check if the working directory has uncommitted changes.
    fn has_changes(&self) -> Result<bool, SnapshotError> {
        let statuses = self.repo.statuses(None)?;
        Ok(!statuses.is_empty())
    }

    /// Capture dirty working state by adding all changes and creating a temp commit
    /// on the snapshot branch, then restoring the original branch.
    fn capture_dirty_state(&self, snapshot_branch: &str) -> Result<(), SnapshotError> {
        // Remember current HEAD reference
        let head_ref = self.repo.head()?;
        let original_ref_name = head_ref.name().map(|s| s.to_string());

        // Point HEAD at the snapshot branch
        self.repo
            .set_head(&format!("refs/heads/{snapshot_branch}"))?;

        // Stage all changes (tracked and untracked)
        let mut index = self.repo.index()?;
        index.add_all(["."], git2::IndexAddOption::DEFAULT, None)?;
        index.write()?;
        let tree_oid = index.write_tree()?;
        let tree = self.repo.find_tree(tree_oid)?;

        let parent = self
            .repo
            .find_branch(snapshot_branch, BranchType::Local)?
            .get()
            .peel_to_commit()?;

        let sig = self.make_signature()?;
        self.repo.commit(
            Some(&format!("refs/heads/{snapshot_branch}")),
            &sig,
            &sig,
            "intent-gate: snapshot of working state",
            &tree,
            &[&parent],
        )?;

        // Restore original HEAD
        if let Some(ref_name) = original_ref_name {
            self.repo.set_head(&ref_name)?;
        }

        // Mixed reset to HEAD commit: resets index to match HEAD but keeps working dir as-is
        let head_commit = self.repo.head()?.peel_to_commit()?;
        self.repo
            .reset(head_commit.as_object(), git2::ResetType::Mixed, None)?;

        debug!("captured dirty state in snapshot branch");
        Ok(())
    }

    fn delete_branch(&self, branch_name: &str) -> Result<(), SnapshotError> {
        let mut branch = self
            .repo
            .find_branch(branch_name, BranchType::Local)
            .map_err(|_| SnapshotError::NotFound {
                id: branch_name.to_string(),
            })?;
        branch.delete()?;
        debug!("deleted branch: {branch_name}");
        Ok(())
    }

    fn make_signature(&self) -> Result<Signature<'_>, SnapshotError> {
        Signature::now("intent-gate", "intent-gate@localhost").map_err(|e| {
            SnapshotError::GitError {
                message: "failed to create git signature".into(),
                source: e,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Create a temp directory with an initialized git repo and an initial commit.
    fn temp_repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path()).unwrap();

        // Create an initial commit so HEAD exists
        let sig = Signature::now("test", "test@test.com").unwrap();
        let mut index = repo.index().unwrap();

        let file_path = dir.path().join("initial.txt");
        fs::write(&file_path, "initial content").unwrap();
        index
            .add_all(["."], git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        index.write().unwrap();
        let tree_oid = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_oid).unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "initial commit", &tree, &[])
            .unwrap();

        // Drop repo references before returning (tree borrows repo)
        drop(tree);
        drop(index);
        drop(repo);

        dir
    }

    #[test]
    fn create_and_list_snapshot() {
        let dir = temp_repo();
        let mgr = SnapshotManager::open(dir.path()).unwrap();

        let id = mgr.create().unwrap();
        assert!(id.0.starts_with(SNAPSHOT_PREFIX));

        let snapshots = mgr.list().unwrap();
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].0, id.0);
    }

    #[test]
    fn create_and_commit_cleans_up() {
        let dir = temp_repo();
        let mgr = SnapshotManager::open(dir.path()).unwrap();

        let id = mgr.create().unwrap();
        mgr.commit(&id).unwrap();

        let snapshots = mgr.list().unwrap();
        assert!(snapshots.is_empty());
    }

    #[test]
    fn rollback_restores_file_state() {
        let dir = temp_repo();
        let mgr = SnapshotManager::open(dir.path()).unwrap();

        let file_path = dir.path().join("initial.txt");
        let original = fs::read_to_string(&file_path).unwrap();

        let id = mgr.create().unwrap();

        // Make a change after the snapshot
        fs::write(&file_path, "modified content").unwrap();
        assert_eq!(fs::read_to_string(&file_path).unwrap(), "modified content");

        // Rollback should restore
        mgr.rollback(&id).unwrap();
        assert_eq!(fs::read_to_string(&file_path).unwrap(), original);
    }

    #[test]
    fn rollback_cleans_up_snapshot_branch() {
        let dir = temp_repo();
        let mgr = SnapshotManager::open(dir.path()).unwrap();

        let id = mgr.create().unwrap();
        mgr.rollback(&id).unwrap();

        let snapshots = mgr.list().unwrap();
        assert!(snapshots.is_empty());
    }

    #[test]
    fn snapshot_captures_dirty_state() {
        let dir = temp_repo();

        // Dirty the working directory before creating snapshot
        let new_file = dir.path().join("dirty.txt");
        fs::write(&new_file, "uncommitted work").unwrap();

        let mgr = SnapshotManager::open(dir.path()).unwrap();
        let id = mgr.create().unwrap();

        // Remove the dirty file and make other changes
        fs::remove_file(&new_file).unwrap();
        fs::write(dir.path().join("initial.txt"), "overwritten").unwrap();

        // Rollback should restore the dirty state
        mgr.rollback(&id).unwrap();
        assert!(new_file.exists());
        assert_eq!(fs::read_to_string(&new_file).unwrap(), "uncommitted work");
    }

    #[test]
    fn not_a_repo_error() {
        let dir = tempfile::tempdir().unwrap();
        let err = SnapshotManager::open(dir.path()).unwrap_err();
        assert!(matches!(err, SnapshotError::NotARepo { .. }));
    }

    #[test]
    fn rollback_nonexistent_snapshot() {
        let dir = temp_repo();
        let mgr = SnapshotManager::open(dir.path()).unwrap();

        let fake_id = SnapshotId("intent-gate/snapshot-nonexistent".into());
        let err = mgr.rollback(&fake_id).unwrap_err();
        assert!(matches!(err, SnapshotError::NotFound { .. }));
    }
}
