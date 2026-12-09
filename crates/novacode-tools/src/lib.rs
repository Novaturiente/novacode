//! Tool trait, ExecutionEnv, output guards, file queue and the built-in tools (L5).

pub mod ask;
pub mod bash;
pub mod edit;
pub mod env;
pub mod files;
pub mod guard;
pub mod image;
pub mod patch;
pub mod process;
pub mod read;
pub mod sandbox;
pub mod search;
pub mod todo;
pub mod toolsearch;
pub mod worktree;
pub mod write;

use futures_util::future::BoxFuture;
use novacode_types::{Block, ToolDef};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use env::{ExecutionEnv, LocalEnv, SandboxedEnv};
pub use files::FileState;

/// What a tool returns. `details` is UI-only and never sent to a model.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    pub content: Vec<Block>,
    pub is_error: bool,
    pub details: Option<Value>,
}

impl ToolOutput {
    pub fn text(t: impl Into<String>) -> Self {
        Self {
            content: vec![Block::text(t)],
            is_error: false,
            details: None,
        }
    }
    pub fn error(t: impl Into<String>) -> Self {
        Self {
            content: vec![Block::text(t)],
            is_error: true,
            details: None,
        }
    }
}

/// How a tool reaches the model (L5.16). Each tool declares its default; settings
/// (`tools.<name>.exposure`) override it (L4.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
// The schemars descriptions are what editors show for `mcp.json` (L7.4).
#[schemars(description = "How a tool reaches the model.")]
pub enum Exposure {
    /// Declared to the model.
    Listed,
    /// Callable only from codemode scripts (L7.5). `codemode` is pi's spelling.
    #[serde(alias = "codemode")]
    #[schemars(description = "Callable only from codemode scripts.")]
    CodemodeOnly,
    /// Found through `tool_search` (L5.17).
    #[schemars(description = "Found through `tool_search`.")]
    Deferred,
    /// Only the user and the UI use it.
    Hidden,
}

pub type Tools = Vec<Arc<dyn Tool>>;

/// Tools split by exposure (L5.16).
#[derive(Default)]
pub struct Exposed {
    /// In the request.
    pub listed: Tools,
    /// Found with `tool_search` (L5.17), so their declarations cost no tokens.
    pub deferred: Tools,
    /// Reachable only from codemode scripts (L7.5).
    pub scripted: Tools,
}

impl Exposed {
    /// Everything a codemode script may call.
    pub fn scriptable(&self) -> Tools {
        self.listed
            .iter()
            .chain(&self.deferred)
            .chain(&self.scripted)
            .cloned()
            .collect()
    }
}

pub fn exposed(tools: Vec<Arc<dyn Tool>>, overrides: impl Fn(&str) -> Option<Exposure>) -> Exposed {
    let mut e = Exposed::default();
    for t in tools {
        match overrides(t.name()).unwrap_or(t.exposure()) {
            Exposure::Listed => e.listed.push(t),
            Exposure::Deferred => e.deferred.push(t),
            Exposure::CodemodeOnly => e.scripted.push(t),
            Exposure::Hidden => {}
        }
    }
    e
}

/// Runs a tool call through the session's pipeline from inside another tool
/// (codemode, L3.11): same lookup, permissions, hooks and output guards.
pub trait Nested: Send + Sync {
    fn call(&self, name: String, args: Value, ctx: ToolCtx) -> BoxFuture<'static, ToolOutput>;
    /// What a script can call: definitions, the MCP server of `server__tool` names,
    /// and the declared output schema ([`Tool::output_schema`]).
    fn tools(&self) -> Vec<(ToolDef, Option<String>, Option<Value>)>;
    /// Session clock of time spent waiting on the user (approval cards, `ask_user`),
    /// a wait still going counted up to now. Scripts take differences of it.
    fn user_wait(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
}

/// Which end of a long output to keep (L5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Head,
    Tail,
}

/// Per-call context handed to [`Tool::execute`].
#[derive(Clone)]
pub struct ToolCtx {
    pub cwd: PathBuf,
    pub env: Arc<dyn ExecutionEnv>,
    pub cancel: CancellationToken,
    /// Progress text for the UI (bash output). Sends never block.
    pub updates: Option<mpsc::Sender<String>>,
    pub files: Arc<FileState>,
    pub session_id: String,
    /// The session's process manager (L5.11); bash hands timed-out commands to it.
    pub processes: Option<Arc<process::ProcessManager>>,
    /// The model takes tool changes in-line (L4.8): found tools are called directly.
    pub native_tools: bool,
    /// Nested calls through the pipeline (codemode); None inside a nested call.
    pub nested: Option<Arc<dyn Nested>>,
    /// A codemode script is the caller: the output goes to code, not the model, so
    /// it is neither clipped nor paged (the script's own output is).
    pub script: bool,
}

impl ToolCtx {
    /// Resolve a model-supplied path against the cwd, expanding `~`.
    pub fn path(&self, p: &str) -> PathBuf {
        let p = p.trim();
        if let Some(rest) = p.strip_prefix("~/")
            && let Some(home) = novacode_base::platform::home()
        {
            return Path::new(&home).join(rest);
        }
        self.cwd.join(p)
    }

    pub fn update(&self, text: String) {
        if let Some(tx) = &self.updates {
            let _ = tx.try_send(text); // a slow UI drops progress, never blocks the tool
        }
    }
}

/// One tool (L5.1). Rendering belongs to the UI.
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    /// JSON schema of the arguments, fixed key order.
    fn schema(&self) -> Value;
    /// Run alone: a batch containing this tool runs sequentially (L3.3).
    fn sequential(&self) -> bool {
        false
    }
    /// Can produce large output; gets `accept_large_output` (L5.3).
    fn large_output(&self) -> bool {
        true
    }
    fn keep(&self) -> Keep {
        Keep::Head
    }
    /// Default exposure (L5.16); settings can override it.
    fn exposure(&self) -> Exposure {
        Exposure::Listed
    }
    /// Declared to only read (MCP `readOnlyHint`, extension `readOnly`), so it runs
    /// in read-only mode. Built-in tools are judged by name in the policy.
    fn read_only(&self) -> bool {
        false
    }
    /// Lines for the prompt's `tool_guidelines` section, sent only while this tool is listed.
    fn guidelines(&self) -> &[&str] {
        &[]
    }
    /// JSON schema of the structured result a codemode script receives (MCP
    /// `outputSchema`); `None` = the script gets the output text.
    fn output_schema(&self) -> Option<Value> {
        None
    }
    fn execute<'a>(&'a self, args: Value, ctx: &'a ToolCtx) -> BoxFuture<'a, ToolOutput>;

    fn def(&self) -> ToolDef {
        ToolDef {
            name: self.name().into(),
            description: self.description().into(),
            schema: self.schema(),
        }
    }
}

/// Schema for typed args, generated by schemars and stripped of noise the model doesn't need.
/// The guidelines of these tools in tool order, each line once.
pub fn guidelines(tools: &[Arc<dyn Tool>]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for g in tools.iter().flat_map(|t| t.guidelines()) {
        if !out.iter().any(|o| o == g) {
            out.push((*g).to_string());
        }
    }
    out
}

pub fn schema_for<T: schemars::JsonSchema>() -> Value {
    let mut v = serde_json::to_value(schemars::schema_for!(T)).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.remove("$schema");
        o.remove("title");
    }
    v
}

/// Parse typed args, turning serde errors into a model-readable error.
pub fn parse<T: DeserializeOwned>(args: Value) -> Result<T, ToolOutput> {
    serde_json::from_value(args).map_err(|e| ToolOutput::error(format!("invalid arguments: {e}")))
}

/// The default built-in set. `apply_patch` replaces `edit` for model families that use it (L5.7).
pub fn builtins(apply_patch: bool) -> Vec<Arc<dyn Tool>> {
    let edit: Arc<dyn Tool> = if apply_patch {
        Arc::new(patch::ApplyPatch)
    } else {
        Arc::new(edit::Edit)
    };
    vec![
        Arc::new(read::Read::default()),
        Arc::new(write::Write),
        edit,
        Arc::new(bash::Bash),
        Arc::new(search::Grep),
        Arc::new(search::Find),
        Arc::new(search::Ls),
    ]
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::*;

    pub fn ctx(dir: &Path) -> ToolCtx {
        ToolCtx {
            cwd: dir.to_path_buf(),
            env: Arc::new(LocalEnv),
            cancel: CancellationToken::new(),
            updates: None,
            files: Arc::new(FileState::default()),
            session_id: "test".into(),
            processes: None,
            native_tools: false,
            nested: None,
            script: false,
        }
    }

    pub fn text(o: &ToolOutput) -> String {
        o.content
            .iter()
            .filter_map(|b| match b {
                Block::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod exposure_tests {
    use super::*;

    #[test]
    fn guidelines_follow_the_tool_set() {
        let edit = guidelines(&builtins(false)).join("\n");
        assert!(edit.contains("`edit`, not with sed") && edit.contains("non-interactive"));
        assert!(!edit.contains("apply_patch"));
        let patch = guidelines(&builtins(true)).join("\n");
        assert!(patch.contains("`apply_patch`, not with sed") && !patch.contains("`edit`"));
        // Only listed tools reach the prompt: without bash, no bash guideline.
        let no_bash: Vec<_> = builtins(false).into_iter().filter(|t| t.name() != "bash").collect();
        assert!(!guidelines(&no_bash).join("").contains("non-interactive"));
    }

    #[test]
    fn settings_override_the_declared_exposure() {
        let names = |t: Vec<Arc<dyn Tool>>| t.iter().map(|t| t.name().to_string()).collect::<Vec<_>>();
        assert_eq!(
            names(exposed(builtins(false), |_| None).listed).len(),
            7,
            "built-ins are listed by default"
        );
        let e = exposed(builtins(false), |n| match n {
            "ls" => Some(Exposure::Hidden),
            "find" => Some(Exposure::CodemodeOnly),
            "grep" => Some(Exposure::Deferred),
            _ => None,
        });
        assert_eq!(names(e.scriptable()), ["read", "write", "edit", "bash", "grep", "find"]);
        let (listed, deferred) = (e.listed, e.deferred);
        assert_eq!(names(listed), ["read", "write", "edit", "bash"]);
        assert_eq!(names(deferred), ["grep"]);
        let e: Exposure = serde_json::from_value(serde_json::json!("codemode-only")).unwrap();
        assert_eq!(e, Exposure::CodemodeOnly);
    }
}
