//! Uroboro intent types and intent store abstraction.
//!
//! An intent is a uroboro entry that explains *what* an agent plans to do
//! and *why*. The intent gate requires a `dec` (decision) entry to exist
//! before allowing an action. This module defines the entry types and
//! the store trait for querying them.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum IntentError {
    #[error("failed to read intent file '{path}'")]
    ReadError {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse intent file '{path}'")]
    ParseError {
        path: String,
        #[source]
        source: serde_json::Error,
    },
}

/// The type of uroboro entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryType {
    /// Decision with alternatives considered — the only type that satisfies intent.
    Dec,
    /// Capture/observation.
    Cap,
    /// Correction/fix.
    Fix,
    /// Blocker.
    Blk,
    /// Milestone.
    Milestone,
}

impl std::fmt::Display for EntryType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EntryType::Dec => write!(f, "dec"),
            EntryType::Cap => write!(f, "cap"),
            EntryType::Fix => write!(f, "fix"),
            EntryType::Blk => write!(f, "blk"),
            EntryType::Milestone => write!(f, "milestone"),
        }
    }
}

/// A single uroboro entry representing logged intent or observation.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct IntentEntry {
    pub project: String,
    pub entry_type: EntryType,
    pub timestamp: DateTime<Utc>,
    pub content: String,
    /// Paths or scopes this entry relates to (e.g., "src/client/lua.rs", "mod/**")
    #[serde(default)]
    pub scope: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl IntentEntry {
    /// Check if this entry's scope covers the given path.
    /// An entry with an empty scope is treated as covering everything (broad intent).
    pub fn covers_path(&self, path: &str) -> bool {
        if self.scope.is_empty() {
            return true;
        }

        let match_opts = glob::MatchOptions {
            case_sensitive: true,
            require_literal_separator: false,
            require_literal_leading_dot: false,
        };

        self.scope.iter().any(|pattern_str| {
            // Try glob match first, fall back to exact prefix match
            if let Ok(pattern) = glob::Pattern::new(pattern_str) {
                pattern.matches_with(path, match_opts)
            } else {
                path.starts_with(pattern_str)
            }
        })
    }

    /// Check if this entry is within the given time window from `now`.
    pub fn is_within_window(&self, now: DateTime<Utc>, window: Duration) -> bool {
        let age = now - self.timestamp;
        age <= window
    }
}

/// Abstraction over intent storage backends.
/// FileIntentStore for testing, UroboroIntentStore for live use.
pub trait IntentStore {
    fn find_matching(
        &self,
        project: &str,
        path: &str,
        now: DateTime<Utc>,
        window: Duration,
    ) -> Result<Option<IntentEntry>, IntentError>;
}

/// Reads intent entries from a local JSON file.
/// Format: array of IntentEntry objects.
pub struct FileIntentStore {
    entries: Vec<IntentEntry>,
}

impl FileIntentStore {
    pub fn load(path: &Path) -> Result<Self, IntentError> {
        let content = std::fs::read_to_string(path).map_err(|e| IntentError::ReadError {
            path: path.display().to_string(),
            source: e,
        })?;
        let entries: Vec<IntentEntry> =
            serde_json::from_str(&content).map_err(|e| IntentError::ParseError {
                path: path.display().to_string(),
                source: e,
            })?;
        Ok(Self { entries })
    }

    /// Create a store from entries directly (useful for tests).
    pub fn from_entries(entries: Vec<IntentEntry>) -> Self {
        Self { entries }
    }
}

impl IntentStore for FileIntentStore {
    fn find_matching(
        &self,
        project: &str,
        path: &str,
        now: DateTime<Utc>,
        window: Duration,
    ) -> Result<Option<IntentEntry>, IntentError> {
        // Find the most recent `dec` entry that matches project, path, and is within window
        let matching = self
            .entries
            .iter()
            .filter(|e| e.entry_type == EntryType::Dec)
            .filter(|e| e.project == project)
            .filter(|e| e.covers_path(path))
            .filter(|e| e.is_within_window(now, window))
            .max_by_key(|e| e.timestamp);

        Ok(matching.cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries(now: DateTime<Utc>) -> Vec<IntentEntry> {
        vec![
            IntentEntry {
                project: "doug-nauvis".into(),
                entry_type: EntryType::Dec,
                timestamp: now - Duration::seconds(60),
                content: "Modify control.lua to fix inserter logic".into(),
                scope: vec!["mod/**/*.lua".into()],
                tags: vec![],
            },
            IntentEntry {
                project: "doug-nauvis".into(),
                entry_type: EntryType::Cap,
                timestamp: now - Duration::seconds(30),
                content: "Observed inserter placing items incorrectly".into(),
                scope: vec!["mod/control.lua".into()],
                tags: vec![],
            },
            IntentEntry {
                project: "doug-nauvis".into(),
                entry_type: EntryType::Dec,
                timestamp: now - Duration::seconds(600),
                content: "Old decision about bridge changes".into(),
                scope: vec!["bridge/**/*.py".into()],
                tags: vec![],
            },
            IntentEntry {
                project: "other-project".into(),
                entry_type: EntryType::Dec,
                timestamp: now - Duration::seconds(30),
                content: "Decision for different project".into(),
                scope: vec!["mod/**/*.lua".into()],
                tags: vec![],
            },
        ]
    }

    #[test]
    fn matching_intent_within_window() {
        let now = Utc::now();
        let store = FileIntentStore::from_entries(sample_entries(now));
        let result = store
            .find_matching(
                "doug-nauvis",
                "mod/control.lua",
                now,
                Duration::seconds(300),
            )
            .unwrap();
        assert!(result.is_some());
        assert!(result.unwrap().content.contains("inserter logic"));
    }

    #[test]
    fn no_matching_intent_for_path() {
        let now = Utc::now();
        let store = FileIntentStore::from_entries(sample_entries(now));
        let result = store
            .find_matching(
                "doug-nauvis",
                "factorioctl/src/main.rs",
                now,
                Duration::seconds(300),
            )
            .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn expired_intent_not_returned() {
        let now = Utc::now();
        let store = FileIntentStore::from_entries(sample_entries(now));
        // Bridge decision was 600s ago, window is 300s
        let result = store
            .find_matching("doug-nauvis", "bridge/main.py", now, Duration::seconds(300))
            .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn cap_entry_not_treated_as_intent() {
        let now = Utc::now();
        // Only the cap entry covers this exact path within window,
        // but cap != dec so it shouldn't match
        let entries = vec![IntentEntry {
            project: "doug-nauvis".into(),
            entry_type: EntryType::Cap,
            timestamp: now - Duration::seconds(10),
            content: "Just an observation".into(),
            scope: vec!["specific/file.lua".into()],
            tags: vec![],
        }];
        let store = FileIntentStore::from_entries(entries);
        let result = store
            .find_matching(
                "doug-nauvis",
                "specific/file.lua",
                now,
                Duration::seconds(300),
            )
            .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn wrong_project_not_matched() {
        let now = Utc::now();
        let store = FileIntentStore::from_entries(sample_entries(now));
        let result = store
            .find_matching(
                "wrong-project",
                "mod/control.lua",
                now,
                Duration::seconds(300),
            )
            .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn empty_scope_covers_everything() {
        let now = Utc::now();
        let entries = vec![IntentEntry {
            project: "test".into(),
            entry_type: EntryType::Dec,
            timestamp: now - Duration::seconds(10),
            content: "Broad decision covering all files".into(),
            scope: vec![],
            tags: vec![],
        }];
        let store = FileIntentStore::from_entries(entries);
        let result = store
            .find_matching("test", "any/path/at/all.rs", now, Duration::seconds(300))
            .unwrap();
        assert!(result.is_some());
    }

    #[test]
    fn covers_path_glob_matching() {
        let entry = IntentEntry {
            project: "test".into(),
            entry_type: EntryType::Dec,
            timestamp: Utc::now(),
            content: "test".into(),
            scope: vec!["src/**/*.rs".into()],
            tags: vec![],
        };
        assert!(entry.covers_path("src/main.rs"));
        assert!(entry.covers_path("src/gates/scope.rs"));
        assert!(!entry.covers_path("docs/readme.md"));
    }
}
