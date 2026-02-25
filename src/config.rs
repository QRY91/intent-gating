//! Policy configuration loading and validation.
//!
//! Policy files are TOML documents that define what an autonomous agent
//! is allowed to do. The gate pipeline evaluates actions against these
//! policies. If the policy says no, the action does not happen.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::Path;
use thiserror::Error;

// --- Errors ---

#[derive(Error, Debug)]
pub enum ConfigError {
    #[error("failed to read config file '{path}'")]
    ReadError {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse config file '{path}'")]
    ParseError {
        path: String,
        #[source]
        source: toml::de::Error,
    },

    #[error("invalid glob pattern '{pattern}'")]
    InvalidGlob {
        pattern: String,
        #[source]
        source: glob::PatternError,
    },

    #[error("config validation failed: {message}")]
    ValidationError { message: String },
}

// --- Domain enums ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Create,
    Modify,
    Delete,
    Execute,
}

impl std::str::FromStr for Op {
    type Err = ConfigError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "create" => Ok(Op::Create),
            "modify" => Ok(Op::Modify),
            "delete" => Ok(Op::Delete),
            "execute" => Ok(Op::Execute),
            other => Err(ConfigError::ValidationError {
                message: format!(
                    "unknown operation '{other}', expected: create, modify, delete, execute"
                ),
            }),
        }
    }
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Op::Create => write!(f, "create"),
            Op::Modify => write!(f, "modify"),
            Op::Delete => write!(f, "delete"),
            Op::Execute => write!(f, "execute"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GateName {
    Intent,
    Scope,
    Compile,
    Test,
    Diff,
}

impl fmt::Display for GateName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GateName::Intent => write!(f, "intent"),
            GateName::Scope => write!(f, "scope"),
            GateName::Compile => write!(f, "compile"),
            GateName::Test => write!(f, "test"),
            GateName::Diff => write!(f, "diff"),
        }
    }
}

// --- Config structs ---

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PolicyConfig {
    pub project: ProjectConfig,
    pub policy: Policy,
    pub gates: GateConfig,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProjectConfig {
    pub name: String,
    pub uroboro_project: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Policy {
    pub allowed_paths: Vec<String>,
    pub allowed_operations: Vec<Op>,
    #[serde(default)]
    pub denied_paths: Vec<String>,
}

fn default_intent_window_secs() -> u64 {
    300
}

fn default_timeout_secs() -> u64 {
    120
}

fn default_compile_mode() -> String {
    "check".into()
}

fn default_diff_base() -> String {
    "HEAD".into()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GateConfig {
    pub required: Vec<GateName>,
    #[serde(default = "default_intent_window_secs")]
    pub intent_window_secs: u64,
    /// "check" for cargo check (fast) or "build" for cargo build (full)
    #[serde(default = "default_compile_mode")]
    pub compile_mode: String,
    /// Timeout in seconds for compile and test gates
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    /// Optional test filter pattern (e.g. "gate_tests" to run only matching tests)
    #[serde(default)]
    pub test_filter: Option<String>,
    /// Git ref to diff against (e.g. "HEAD~1", a branch name). Default: "HEAD".
    #[serde(default = "default_diff_base")]
    pub diff_base: String,
    /// Paths that constitute self-modification (glob patterns).
    /// Changes to these paths trigger the highest alert level.
    #[serde(default)]
    pub self_modification_paths: Vec<String>,
    /// Whether to allow interface changes (pub fn/struct/enum signatures).
    #[serde(default = "default_true")]
    pub allow_interface_changes: bool,
}

// --- Loading and validation ---

impl PolicyConfig {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let content = std::fs::read_to_string(path).map_err(|e| ConfigError::ReadError {
            path: path.display().to_string(),
            source: e,
        })?;

        let config: PolicyConfig =
            toml::from_str(&content).map_err(|e| ConfigError::ParseError {
                path: path.display().to_string(),
                source: e,
            })?;

        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.policy.allowed_paths.is_empty() {
            return Err(ConfigError::ValidationError {
                message: "policy must have at least one allowed_paths entry".into(),
            });
        }
        if self.gates.required.is_empty() {
            return Err(ConfigError::ValidationError {
                message: "gates.required must not be empty".into(),
            });
        }
        // Validate all glob patterns are parseable
        for pattern in &self.policy.allowed_paths {
            glob::Pattern::new(pattern).map_err(|e| ConfigError::InvalidGlob {
                pattern: pattern.clone(),
                source: e,
            })?;
        }
        for pattern in &self.policy.denied_paths {
            glob::Pattern::new(pattern).map_err(|e| ConfigError::InvalidGlob {
                pattern: pattern.clone(),
                source: e,
            })?;
        }
        Ok(())
    }
}

impl Policy {
    /// Check if a path is allowed by this policy.
    /// Denied paths take precedence over allowed paths.
    /// A path must match at least one allowed pattern and no denied patterns.
    pub fn is_path_allowed(&self, path: &str) -> Result<bool, ConfigError> {
        let match_opts = glob::MatchOptions {
            case_sensitive: true,
            require_literal_separator: false,
            require_literal_leading_dot: false,
        };

        // Denied paths take precedence
        for pattern_str in &self.denied_paths {
            let pattern =
                glob::Pattern::new(pattern_str).map_err(|e| ConfigError::InvalidGlob {
                    pattern: pattern_str.clone(),
                    source: e,
                })?;
            if pattern.matches_with(path, match_opts) {
                return Ok(false);
            }
        }

        // Must match at least one allowed path
        for pattern_str in &self.allowed_paths {
            let pattern =
                glob::Pattern::new(pattern_str).map_err(|e| ConfigError::InvalidGlob {
                    pattern: pattern_str.clone(),
                    source: e,
                })?;
            if pattern.matches_with(path, match_opts) {
                return Ok(true);
            }
        }

        Ok(false)
    }

    pub fn is_operation_allowed(&self, op: Op) -> bool {
        self.allowed_operations.contains(&op)
    }
}

impl fmt::Display for PolicyConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Policy: {}", self.project.name)?;
        writeln!(f, "Uroboro project: {}", self.project.uroboro_project)?;

        if !self.project.description.is_empty() {
            writeln!(f, "Description: {}", self.project.description)?;
        }

        writeln!(f)?;
        writeln!(f, "Allowed paths:")?;
        for path in &self.policy.allowed_paths {
            writeln!(f, "  - {path}")?;
        }

        if !self.policy.denied_paths.is_empty() {
            writeln!(f)?;
            writeln!(f, "Denied paths:")?;
            for path in &self.policy.denied_paths {
                writeln!(f, "  - {path}")?;
            }
        }

        writeln!(f)?;
        let ops: Vec<String> = self
            .policy
            .allowed_operations
            .iter()
            .map(|o| o.to_string())
            .collect();
        writeln!(f, "Allowed operations: {}", ops.join(", "))?;

        writeln!(f)?;
        let gates: Vec<String> = self.gates.required.iter().map(|g| g.to_string()).collect();
        writeln!(f, "Required gates: {}", gates.join(", "))?;
        write!(f, "Intent window: {}s", self.gates.intent_window_secs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn valid_toml() -> &'static str {
        r#"
[project]
name = "test"
uroboro_project = "test-project"

[policy]
allowed_paths = ["src/**/*.rs"]
allowed_operations = ["modify"]

[gates]
required = ["scope"]
"#
    }

    fn write_temp_config(content: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(content.as_bytes()).unwrap();
        f.flush().unwrap();
        f
    }

    #[test]
    fn load_valid_config() {
        let f = write_temp_config(valid_toml());
        let config = PolicyConfig::load(f.path()).unwrap();
        assert_eq!(config.project.name, "test");
        assert_eq!(config.project.uroboro_project, "test-project");
        assert_eq!(config.policy.allowed_paths, vec!["src/**/*.rs"]);
        assert_eq!(config.policy.allowed_operations, vec![Op::Modify]);
        assert_eq!(config.gates.required, vec![GateName::Scope]);
    }

    #[test]
    fn reject_empty_allowed_paths() {
        let toml = r#"
[project]
name = "test"
uroboro_project = "test"

[policy]
allowed_paths = []
allowed_operations = ["modify"]

[gates]
required = ["scope"]
"#;
        let f = write_temp_config(toml);
        let err = PolicyConfig::load(f.path()).unwrap_err();
        assert!(err.to_string().contains("at least one allowed_paths"));
    }

    #[test]
    fn reject_empty_required_gates() {
        let toml = r#"
[project]
name = "test"
uroboro_project = "test"

[policy]
allowed_paths = ["src/**/*.rs"]
allowed_operations = ["modify"]

[gates]
required = []
"#;
        let f = write_temp_config(toml);
        let err = PolicyConfig::load(f.path()).unwrap_err();
        assert!(err.to_string().contains("must not be empty"));
    }

    #[test]
    fn reject_invalid_glob_pattern() {
        let toml = r#"
[project]
name = "test"
uroboro_project = "test"

[policy]
allowed_paths = ["[invalid"]
allowed_operations = ["modify"]

[gates]
required = ["scope"]
"#;
        let f = write_temp_config(toml);
        let err = PolicyConfig::load(f.path()).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidGlob { .. }));
    }

    #[test]
    fn path_allowed_matches_glob() {
        let policy = Policy {
            allowed_paths: vec!["src/**/*.rs".into()],
            allowed_operations: vec![Op::Modify],
            denied_paths: vec![],
        };
        assert!(policy.is_path_allowed("src/main.rs").unwrap());
        assert!(policy.is_path_allowed("src/gates/scope.rs").unwrap());
    }

    #[test]
    fn path_denied_takes_precedence() {
        let policy = Policy {
            allowed_paths: vec!["src/**/*.rs".into()],
            allowed_operations: vec![Op::Modify],
            denied_paths: vec!["src/secret/**".into()],
        };
        assert!(!policy.is_path_allowed("src/secret/keys.rs").unwrap());
    }

    #[test]
    fn path_not_in_allowlist_is_denied() {
        let policy = Policy {
            allowed_paths: vec!["src/**/*.rs".into()],
            allowed_operations: vec![Op::Modify],
            denied_paths: vec![],
        };
        assert!(!policy.is_path_allowed("docs/readme.md").unwrap());
    }

    #[test]
    fn operation_allowed() {
        let policy = Policy {
            allowed_paths: vec!["*".into()],
            allowed_operations: vec![Op::Create, Op::Modify],
            denied_paths: vec![],
        };
        assert!(policy.is_operation_allowed(Op::Modify));
        assert!(!policy.is_operation_allowed(Op::Delete));
    }

    #[test]
    fn op_from_str() {
        assert_eq!("modify".parse::<Op>().unwrap(), Op::Modify);
        assert_eq!("CREATE".parse::<Op>().unwrap(), Op::Create);
        assert!("destroy".parse::<Op>().is_err());
    }

    #[test]
    fn default_intent_window_applied() {
        let f = write_temp_config(valid_toml());
        let config = PolicyConfig::load(f.path()).unwrap();
        assert_eq!(config.gates.intent_window_secs, 300);
    }

    #[test]
    fn custom_intent_window() {
        let toml = r#"
[project]
name = "test"
uroboro_project = "test"

[policy]
allowed_paths = ["*"]
allowed_operations = ["modify"]

[gates]
required = ["scope"]
intent_window_secs = 60
"#;
        let f = write_temp_config(toml);
        let config = PolicyConfig::load(f.path()).unwrap();
        assert_eq!(config.gates.intent_window_secs, 60);
    }
}
