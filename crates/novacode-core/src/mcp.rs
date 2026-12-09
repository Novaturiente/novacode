//! MCP client (L7.4): stdio and streamable-HTTP servers from `~/.novacode/mcp.json`
//! plus the nearest project `.mcp.json` (Claude Code format, project wins, trust-gated).
//! Servers connect in the background; their tool lists are cached so a session
//! starts with the same tools whether or not a server is up yet. A server with a
//! cached list starts only at its first call (`Idle` until then, L7.4 revision).

use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use novacode_script::codemode::ToolInfo;
use novacode_tools::{Exposure, Tool, ToolCtx, ToolOutput};
use novacode_types::Block;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Notify, mpsc, oneshot, watch};

const PROTOCOL: &str = "2025-06-18";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);

// Doc comments here become `schemas/mcp.schema.json`. Unknown keys are ignored on
// load; the schema flags them so editors catch typos.
/// One server in `mcpServers`: stdio with `command`, HTTP with `url`.
#[derive(Debug, Clone, Deserialize, Default, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(deny_unknown_fields)]
pub struct ServerConfig {
    /// stdio: the program to run. `${VAR}` and `${VAR:-default}` are expanded.
    #[serde(default)]
    pub command: Option<String>,
    /// stdio: its arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// stdio: extra environment variables.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// stdio: working folder, relative to the session's folder (default: that folder).
    #[serde(default)]
    pub cwd: Option<String>,
    /// HTTP: the streamable-HTTP endpoint. Wins over `command` when both are set.
    #[serde(default)]
    pub url: Option<String>,
    /// HTTP: extra headers on every request.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// One line shown to the model next to the server's name.
    #[serde(default)]
    pub description: Option<String>,
    /// listed | codemode-only (default) | deferred | hidden.
    #[serde(default)]
    pub exposure: Option<Exposure>,
    /// Per-tool overrides: `{ "tool": { "exposure": "listed" } }`.
    #[serde(default)]
    pub tools: BTreeMap<String, ToolOverride>,
    /// `true` skips the server.
    #[serde(default)]
    pub disabled: bool,
    /// Seconds without progress before a call fails (default 120).
    #[serde(default)]
    pub timeout: Option<u64>,
    /// OAuth client settings for servers without dynamic registration.
    #[serde(default)]
    pub oauth: crate::mcp_oauth::OAuthConfig,
}

#[derive(Debug, Clone, Deserialize, Default, schemars::JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToolOverride {
    /// How this tool reaches the model, over the server's `exposure`.
    #[serde(default)]
    pub exposure: Option<Exposure>,
}

/// `mcp.json` / `.mcp.json` (Claude Code's format).
#[derive(Deserialize, Default, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
struct File {
    /// Servers by name: letters, digits, `_` and `-`, without `__`.
    #[serde(default)]
    mcp_servers: BTreeMap<String, ServerConfig>,
}

/// The JSON Schema in `schemas/mcp.schema.json`, derived from [`ServerConfig`] plus what
/// serde can't say: the ignored `$schema` and Claude's `type`, the name rule, the
/// `codemode` alias.
pub fn schema() -> Value {
    let mut s = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": format!("{}mcp.schema.json", novacode_base::settings_doc::SCHEMA_BASE),
        "$comment": "Generated from crates/novacode-core/src/mcp.rs; edit there and run its tests with UPDATE_SNAPSHOTS=1.",
        "title": "novacode MCP servers (mcp.json, .mcp.json)",
    });
    if let (Some(s), Ok(Value::Object(derived))) =
        (s.as_object_mut(), serde_json::to_value(schemars::schema_for!(File)))
    {
        for (k, v) in derived {
            s.entry(k).or_insert(v);
        }
    }
    s["properties"]["$schema"] = json!({"type": "string"});
    s["properties"]["mcpServers"]["propertyNames"] = json!({"pattern": "^(?!.*__)[A-Za-z0-9_-]+$"});
    s["$defs"]["ServerConfig"]["properties"]["type"] = json!({
        "description": "Claude Code's transport hint; ignored (novacode goes by `command` or `url`).",
        "enum": ["stdio", "http", "sse"]
    });
    if let Some(one_of) = s["$defs"]["Exposure"]["oneOf"].as_array_mut() {
        one_of.push(json!({"description": "pi's spelling of `codemode-only`.", "const": "codemode"}));
    }
    s
}

/// Where each server came from, for `novacode mcp list`.
#[derive(Debug, Clone)]
pub struct Configured {
    pub name: String,
    pub config: ServerConfig,
    pub source: PathBuf,
}

/// `${VAR}` / `${VAR:-default}` from the environment (Claude Code's format).
pub fn expand(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let Some(end) = rest[i..].find('}') else { break };
        let inner = &rest[i + 2..i + end];
        let (var, def) = inner.split_once(":-").unwrap_or((inner, ""));
        out.push_str(&std::env::var(var).unwrap_or_else(|_| def.to_string()));
        rest = &rest[i + end + 1..];
    }
    out.push_str(rest);
    out
}

/// The folders a project `.mcp.json` is read from, nearest first: `cwd` up to the
/// git top level (the first folder with `.git`), or only `cwd` outside git.
pub fn project_dirs(cwd: &Path) -> Vec<&Path> {
    match cwd.ancestors().position(|d| d.join(".git").exists()) {
        Some(top) => cwd.ancestors().take(top + 1).collect(),
        None => vec![cwd],
    }
}

/// The nearest `.mcp.json` in [`project_dirs`].
pub fn project_file(cwd: &Path) -> Option<PathBuf> {
    project_dirs(cwd)
        .into_iter()
        .map(|d| d.join(".mcp.json"))
        .find(|p| p.is_file())
}

/// Global servers, then the project's (when trusted) replacing same-named ones.
pub fn load(home: &Path, cwd: &Path, trusted: bool) -> (Vec<Configured>, Vec<String>) {
    let mut out: BTreeMap<String, Configured> = BTreeMap::new();
    let mut warnings = Vec::new();
    // Later files win a name: packages' servers, then yours, then the project's.
    type Parsed = Result<BTreeMap<String, ServerConfig>, String>;
    let mut sources: Vec<(PathBuf, Parsed)> = Vec::new();
    for p in crate::packages::enabled(home, cwd, trusted).into_iter().rev() {
        for (f, r) in crate::plugin::Parts::of(&p).mcp() {
            let r = r.and_then(|m| serde_json::from_value(Value::Object(m)).map_err(|e| e.to_string()));
            sources.push((f, r));
        }
    }
    let mut files = vec![home.join("mcp.json")];
    if trusted && let Some(p) = project_file(cwd) {
        files.push(p);
    }
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        let r = serde_json::from_str::<File>(&text)
            .map(|f| f.mcp_servers)
            .map_err(|e| e.to_string());
        sources.push((f, r));
    }
    for (f, r) in sources {
        match r {
            Ok(servers) => {
                for (name, config) in servers {
                    // Names reach provider tool names (`server__tool`) and the log path.
                    let valid =
                        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
                    if name.contains("__") || !valid {
                        warnings.push(format!(
                            "{}: MCP server name `{name}` must be letters, digits, `_` or `-`, without `__`; skipped",
                            f.display()
                        ));
                        continue;
                    }
                    out.insert(
                        name.clone(),
                        Configured {
                            name,
                            config,
                            source: f.clone(),
                        },
                    );
                }
            }
            Err(e) => warnings.push(format!("{}: {e}", f.display())),
        }
    }
    (out.into_values().filter(|c| !c.config.disabled).collect(), warnings)
}

/// One MCP tool as the server described it.
#[derive(Debug, Clone, serde::Serialize, Deserialize, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "inputSchema")]
    pub input_schema: Value,
    /// `readOnlyHint` here lets the tool run in read-only mode.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub annotations: Value,
    /// JSON schema of `structuredContent`, when the server declares one.
    #[serde(default, rename = "outputSchema", skip_serializing_if = "Value::is_null")]
    pub output_schema: Value,
}

/// A tool's exposure: its entry in the server's `tools` map, then the server's
/// `exposure`, default codemode-only. The `tools.<server>__<tool>.exposure`
/// setting wins over this and is applied by the caller.
pub fn exposure(config: &ServerConfig, tool: &str) -> Exposure {
    config
        .tools
        .get(tool)
        .and_then(|o| o.exposure)
        .or(config.exposure)
        .unwrap_or(Exposure::CodemodeOnly)
}

/// Hash of what launches a server: command, args, url, env and header names (not
/// values), and the session `cwd` when the command or an arg looks like a relative
/// path. A cached signature list from another launch config is ignored.
pub fn fingerprint(c: &ServerConfig, cwd: &Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut put = |s: &str| {
        for b in s.bytes().chain([0]) {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
    };
    put(c.command.as_deref().unwrap_or(""));
    put(&c.args.len().to_string());
    c.args.iter().for_each(|a| put(a));
    put(c.url.as_deref().unwrap_or(""));
    c.env.keys().for_each(|k| put(k));
    c.headers.keys().for_each(|k| put(k));
    // shortcut: any non-absolute word with `/` or `.` counts as a relative path;
    // a false hit only costs a cache miss in another directory.
    let relative = |s: &str| !s.starts_with('/') && !s.starts_with('~') && (s.contains('/') || s.contains('.'));
    if c.command.iter().chain(&c.args).any(|s| relative(s)) {
        put(&cwd.to_string_lossy());
    }
    format!("{h:016x}")
}

/// `<home>/cache/mcp-tools/<server>.json`: the codemode signature cache (L7.17).
fn signatures_path(home: &Path, server: &str) -> PathBuf {
    home.join("cache").join("mcp-tools").join(format!("{server}.json"))
}

/// Write a server's tool list to the signature cache, only when it changed.
/// Tool names are the MCP names, without the `server__` prefix (the file is per server).
pub fn write_signatures(home: &Path, cwd: &Path, server: &str, config: &ServerConfig, tools: &[ToolSpec]) {
    let tools: Vec<Value> = tools
        .iter()
        .map(|t| json!({"name": t.name, "description": t.description, "schema": t.input_schema, "output_schema": t.output_schema}))
        .collect();
    let v = json!({"fingerprint": fingerprint(config, cwd), "tools": tools});
    let path = signatures_path(home, server);
    if novacode_base::storage::read_json::<Value>(&path)
        .ok()
        .flatten()
        .as_ref()
        == Some(&v)
    {
        return;
    }
    if let Err(e) = novacode_base::storage::write_json(&path, &v, novacode_base::storage::Durability::Fast) {
        tracing::warn!(server, "MCP signature cache: {e}");
    }
}

/// The cached tools of a server as codemode sees them (`server__tool`, namespace
/// `server`); empty when there is no cache or it came from another launch config.
pub fn cached_signatures(home: &Path, cwd: &Path, server: &str, config: &ServerConfig) -> Vec<ToolInfo> {
    let Some(v) = novacode_base::storage::read_json::<Value>(&signatures_path(home, server))
        .ok()
        .flatten()
    else {
        return Vec::new();
    };
    if v["fingerprint"].as_str() != Some(fingerprint(config, cwd).as_str()) {
        return Vec::new();
    }
    v["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some(ToolInfo {
                name: format!("{server}__{}", t["name"].as_str()?),
                description: t["description"].as_str().unwrap_or_default().to_string(),
                schema: t["schema"].clone(),
                namespace: Some(server.to_string()),
                output_schema: t["output_schema"].is_object().then(|| t["output_schema"].clone()),
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// Not started: its tools come from the cache; it starts at its first call.
    Idle,
    Connecting,
    Ready,
    Failed(String),
}

type Pending = Arc<Mutex<HashMap<u64, (oneshot::Sender<Result<Value, String>>, Arc<Notify>)>>>;

enum Transport {
    Stdio {
        tx: mpsc::UnboundedSender<String>,
        pending: Pending,
        pid: Option<u32>,
    },
    Http {
        url: String,
        headers: BTreeMap<String, String>,
        session: Mutex<Option<String>>,
        http: reqwest::Client,
        /// Bearer tokens from `novacode mcp login`; unused when headers set Authorization.
        auth: Option<crate::mcp_oauth::Auth>,
        name: String,
    },
}

impl Drop for Transport {
    fn drop(&mut self) {
        if let Transport::Stdio { pid: Some(pid), .. } = self {
            novacode_tools::process::kill_group_now(*pid);
        }
    }
}

struct Conn {
    transport: Transport,
    ids: AtomicU64,
}

/// A stdio request still waiting when dropped: forget it and send `notifications/cancelled`.
struct CancelOnDrop<'a> {
    id: u64,
    pending: &'a Pending,
    tx: &'a mpsc::UnboundedSender<String>,
    /// `None` once answered.
    reason: Option<&'static str>,
}

impl Drop for CancelOnDrop<'_> {
    fn drop(&mut self) {
        if let Some(reason) = self.reason {
            self.pending.lock().unwrap().remove(&self.id);
            let _ = self.tx.send(
                json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": self.id, "reason": reason}})
                    .to_string(),
            );
        }
    }
}

impl Conn {
    /// One JSON-RPC request; `progress` is notified on each progress notification.
    async fn request(&self, method: &str, params: Value, idle: Duration) -> Result<Value, String> {
        let id = self.ids.fetch_add(1, Ordering::Relaxed);
        let mut params = params;
        if let Some(o) = params.as_object_mut() {
            o.insert("_meta".into(), json!({ "progressToken": id }));
        }
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        match &self.transport {
            Transport::Stdio { tx, pending, .. } => {
                let (otx, mut orx) = oneshot::channel();
                let progress = Arc::new(Notify::new());
                pending.lock().unwrap().insert(id, (otx, progress.clone()));
                // Dropped unfinished (Esc drops this future, or the timeout): tell the server to stop.
                let mut guard = CancelOnDrop {
                    id,
                    pending,
                    tx,
                    reason: Some("cancelled"),
                };
                if tx.send(msg.to_string()).is_err() {
                    return Err("the server has exited".into());
                }
                loop {
                    tokio::select! {
                        r = &mut orx => {
                            guard.reason = None;
                            return r.unwrap_or_else(|_| Err("the server has exited".into()));
                        }
                        _ = progress.notified() => continue,
                        _ = tokio::time::sleep(idle) => {
                            guard.reason = Some("timeout");
                            return Err(format!("no answer or progress for {}s", idle.as_secs()));
                        }
                    }
                }
            }
            Transport::Http { .. } => self.http(msg, Some(id), idle).await,
        }
    }

    async fn notify(&self, method: &str) {
        let msg = json!({ "jsonrpc": "2.0", "method": method });
        match &self.transport {
            Transport::Stdio { tx, .. } => {
                let _ = tx.send(msg.to_string());
            }
            Transport::Http { .. } => {
                let _ = self.http(msg, None, Duration::from_secs(10)).await;
            }
        }
    }

    // shortcut: no GET listening stream, so server-initiated notifications over HTTP are missed.
    async fn http(&self, msg: Value, id: Option<u64>, idle: Duration) -> Result<Value, String> {
        let Transport::Http {
            url,
            headers,
            session,
            http,
            auth,
            name,
        } = &self.transport
        else {
            unreachable!()
        };
        let mut token = match auth {
            Some(a) => a.token().await?,
            None => None,
        };
        let mut retried = false;
        let resp = loop {
            let resp = self.post(url, headers, session, http, &msg, token.as_deref()).await?;
            // 401, or 403 asking for more scope: refresh once, else say how to log in.
            let insufficient = resp.status().as_u16() == 403
                && resp
                    .headers()
                    .get("www-authenticate")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|h| h.contains("insufficient_scope"));
            if resp.status().as_u16() != 401 && !insufficient {
                break resp;
            }
            let Some(a) = auth else { break resp };
            match (&token, retried) {
                (Some(t), false) if !insufficient => {
                    retried = true;
                    match a.refresh(t).await {
                        Ok(t) => token = Some(t),
                        Err(e) => return Err(format!("{e}; run `novacode mcp login {name}`")),
                    }
                }
                _ if insufficient => {
                    return Err(format!(
                        "the server wants more permissions; run `novacode mcp login {name}` again"
                    ));
                }
                _ => return Err(format!("the server needs a login; run `novacode mcp login {name}`")),
            }
        };
        if let Some(s) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            *session.lock().unwrap() = Some(s.to_string());
        }
        let status = resp.status();
        let Some(id) = id else { return Ok(Value::Null) };
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            let hint = if status.as_u16() == 401 {
                " (set an Authorization header, or run `novacode mcp login`)"
            } else {
                ""
            };
            return Err(format!(
                "HTTP {}{hint}: {}",
                status.as_u16(),
                body.chars().take(300).collect::<String>()
            ));
        }
        self.read_answer(resp, id, idle).await
    }

    async fn post(
        &self,
        url: &str,
        headers: &BTreeMap<String, String>,
        session: &Mutex<Option<String>>,
        http: &reqwest::Client,
        msg: &Value,
        token: Option<&str>,
    ) -> Result<reqwest::Response, String> {
        let mut req = http
            .post(url)
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
            .header("mcp-protocol-version", PROTOCOL)
            .body(msg.to_string());
        for (k, v) in headers {
            req = req.header(k, expand(v));
        }
        if let Some(s) = session.lock().unwrap().clone() {
            req = req.header("mcp-session-id", s);
        }
        if let Some(t) = token
            && !headers.keys().any(|k| k.eq_ignore_ascii_case("authorization"))
        {
            req = req.bearer_auth(t);
        }
        req.send().await.map_err(|e| e.to_string())
    }

    async fn read_answer(&self, resp: reqwest::Response, id: u64, idle: Duration) -> Result<Value, String> {
        let sse = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| c.starts_with("text/event-stream"));
        let mut stream = resp.bytes_stream();
        let mut parser = novacode_ai::sse::SseParser::default();
        let (mut json, mut total) = (Vec::new(), 0usize);
        loop {
            let chunk = tokio::time::timeout(idle, stream.next())
                .await
                .map_err(|_| format!("no answer or progress for {}s", idle.as_secs()))?;
            let Some(chunk) = chunk else {
                if sse {
                    return Err("the stream ended without an answer".into());
                }
                return answer(&serde_json::from_slice(&json).map_err(|e| e.to_string())?);
            };
            let chunk = chunk.map_err(|e| e.to_string())?;
            total += chunk.len();
            if total > MAX_REPLY_BYTES {
                // Dropping the stream closes the connection.
                return Err(format!("reply over {} MiB, refused", MAX_REPLY_BYTES >> 20));
            }
            if !sse {
                json.extend_from_slice(&chunk);
                continue;
            }
            for ev in parser.push(&chunk) {
                let Ok(v) = serde_json::from_str::<Value>(&ev.data) else {
                    continue;
                };
                if reply_id(&v["id"]) == Some(id) {
                    return answer(&v);
                }
            }
        }
    }
}

/// Largest HTTP reply read for one call (pi's message limit), so a broken server can't fill memory.
const MAX_REPLY_BYTES: usize = 16 << 20;

fn provider_safe(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A reply's id: some servers echo our numeric id back as a string ("1"), which must still match.
fn reply_id(id: &Value) -> Option<u64> {
    id.as_u64().or_else(|| id.as_str()?.parse().ok())
}

/// Anthropic rejects a whole request when any tool property name is outside
/// ^[a-zA-Z0-9_.-]{1,64}$, so every property name, nested ones too, is checked.
fn schema_declarable(s: &Value) -> bool {
    let name_ok =
        |n: &str| (1..=64).contains(&n.len()) && n.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    match s {
        Value::Array(a) => a.iter().all(schema_declarable),
        Value::Object(o) => {
            let props = o.get("properties").and_then(Value::as_object);
            props.is_none_or(|p| p.iter().all(|(k, v)| name_ok(k) && schema_declarable(v)))
                && [
                    "items",
                    "prefixItems",
                    "additionalProperties",
                    "not",
                    "anyOf",
                    "oneOf",
                    "allOf",
                ]
                .iter()
                .all(|k| o.get(*k).is_none_or(schema_declarable))
                && ["$defs", "definitions"]
                    .iter()
                    .filter_map(|k| o.get(*k).and_then(Value::as_object))
                    .all(|d| d.values().all(schema_declarable))
        }
        _ => true,
    }
}

fn answer(v: &Value) -> Result<Value, String> {
    if let Some(e) = v.get("error") {
        return Err(e["message"].as_str().unwrap_or("error").to_string());
    }
    Ok(v["result"].clone())
}

/// Spawn a stdio server and its reader/writer tasks.
fn spawn_stdio(c: &ServerConfig, cwd: &Path, log: &Path) -> Result<Transport, String> {
    let cmd = c.command.as_deref().ok_or("no command or url")?;
    let mut p = tokio::process::Command::new(expand(cmd));
    p.args(c.args.iter().map(|a| expand(a)))
        .envs(c.env.iter().map(|(k, v)| (k, expand(v))))
        .current_dir(
            c.cwd
                .as_deref()
                .map(|d| cwd.join(expand(d)))
                .unwrap_or_else(|| cwd.to_path_buf()),
        )
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true);
    novacode_base::platform::own_group(p.as_std_mut());
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Append, so a reconnect after a crash keeps the stderr that explains it; reset past 1 MiB.
    let big = std::fs::metadata(log).is_ok_and(|m| m.len() > 1 << 20);
    p.stderr(
        std::fs::OpenOptions::new()
            .create(true)
            .append(!big)
            .write(true)
            .truncate(big)
            .open(log)
            .map(std::process::Stdio::from)
            .unwrap_or_else(|_| std::process::Stdio::null()),
    );
    let mut child = p.spawn().map_err(|e| format!("could not start `{cmd}`: {e}"))?;
    let pid = child.id();
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let pending: Pending = Arc::default();
    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if stdin.write_all(format!("{line}\n").as_bytes()).await.is_err() {
                break;
            }
            let _ = stdin.flush().await;
        }
    });
    let (p2, tx2) = (pending.clone(), tx.clone());
    tokio::spawn(async move {
        let _child = child;
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match (v.get("id"), v.get("method").and_then(|m| m.as_str())) {
                // A request from the server: answer ping, refuse the rest.
                (Some(id), Some(m)) => {
                    let reply = if m == "ping" {
                        json!({"jsonrpc": "2.0", "id": id, "result": {}})
                    } else {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported"}})
                    };
                    let _ = tx2.send(reply.to_string());
                }
                (Some(id), None) => {
                    if let Some((done, _)) = reply_id(id).and_then(|id| p2.lock().unwrap().remove(&id)) {
                        let _ = done.send(answer(&v));
                    }
                }
                (None, Some("notifications/progress")) => {
                    if let Some(t) = v["params"]["progressToken"].as_u64()
                        && let Some((_, n)) = p2.lock().unwrap().get(&t)
                    {
                        n.notify_one();
                    }
                }
                _ => {}
            }
        }
        // The server exited: fail everything still waiting.
        for (_, (done, _)) in p2.lock().unwrap().drain() {
            let _ = done.send(Err("the server has exited".into()));
        }
    });
    Ok(Transport::Stdio { tx, pending, pid })
}

struct Server {
    name: String,
    config: ServerConfig,
    status: watch::Sender<Status>,
    conn: tokio::sync::Mutex<Option<Arc<Conn>>>,
    tools: Mutex<Vec<ToolSpec>>,
}

/// Every configured server of a session.
pub struct Hub {
    servers: Vec<Arc<Server>>,
    cache_dir: PathBuf,
    log_dir: PathBuf,
    cwd: PathBuf,
    home: PathBuf,
}

impl Hub {
    /// Start every server in the background; returns at once.
    pub fn start(servers: Vec<Configured>, home: &Path, cwd: &Path) -> Arc<Hub> {
        let cache_dir = home.join("cache").join("mcp");
        let hub = Arc::new(Hub {
            servers: servers
                .into_iter()
                .map(|c| {
                    let cached: Vec<ToolSpec> =
                        novacode_base::storage::read_json(&cache_dir.join(format!("{}.json", c.name)))
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                    let first = if cached.is_empty() {
                        Status::Connecting
                    } else {
                        Status::Idle
                    };
                    Arc::new(Server {
                        name: c.name,
                        config: c.config,
                        status: watch::channel(first).0,
                        conn: tokio::sync::Mutex::new(None),
                        tools: Mutex::new(cached),
                    })
                })
                .collect(),
            cache_dir,
            log_dir: home.join("logs"),
            cwd: cwd.to_path_buf(),
            home: home.to_path_buf(),
        });
        // Only servers without a cached list start now, so their tools can be found.
        for s in hub.servers.iter().filter(|s| *s.status.borrow() == Status::Connecting) {
            let (hub, s) = (hub.clone(), s.clone());
            tokio::spawn(async move { hub.connect(&s).await });
        }
        hub
    }

    /// Start every server, idle ones too, and wait for each to settle (`novacode mcp list`).
    pub async fn connect_all(&self) {
        for s in &self.servers {
            self.connect(s).await;
        }
    }

    async fn connect(&self, s: &Arc<Server>) -> Option<Arc<Conn>> {
        let mut slot = s.conn.lock().await;
        if let Some(c) = slot.as_ref() {
            return Some(c.clone());
        }
        let _ = s.status.send_replace(Status::Connecting);
        let r = tokio::time::timeout(CONNECT_TIMEOUT, self.handshake(s)).await;
        match r {
            Ok(Ok((conn, tools))) => {
                let path = self.cache_dir.join(format!("{}.json", s.name));
                let _ = novacode_base::storage::write_json(&path, &tools, novacode_base::storage::Durability::Fast);
                write_signatures(&self.home, &self.cwd, &s.name, &s.config, &tools);
                *s.tools.lock().unwrap() = tools;
                let _ = s.status.send_replace(Status::Ready);
                *slot = Some(conn.clone());
                Some(conn)
            }
            Ok(Err(e)) => {
                tracing::warn!(server = %s.name, "MCP connect failed: {e}");
                let _ = s.status.send_replace(Status::Failed(e));
                None
            }
            Err(_) => {
                let _ = s.status.send_replace(Status::Failed(format!(
                    "no answer within {}s",
                    CONNECT_TIMEOUT.as_secs()
                )));
                None
            }
        }
    }

    async fn handshake(&self, s: &Server) -> Result<(Arc<Conn>, Vec<ToolSpec>), String> {
        let transport = match &s.config.url {
            Some(url) => Transport::Http {
                url: expand(url),
                headers: s.config.headers.clone(),
                session: Mutex::new(None),
                http: novacode_ai::http::client(),
                auth: Some(crate::mcp_oauth::Auth::new(&self.home, &s.name, &expand(url))),
                name: s.name.clone(),
            },
            None => spawn_stdio(&s.config, &self.cwd, &self.log_dir.join(format!("mcp-{}.log", s.name)))?,
        };
        let conn = Arc::new(Conn {
            transport,
            ids: AtomicU64::new(1),
        });
        let idle = Duration::from_secs(30);
        conn.request(
            "initialize",
            json!({ "protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": { "name": "novacode", "version": env!("CARGO_PKG_VERSION") } }),
            idle,
        )
        .await?;
        conn.notify("notifications/initialized").await;
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..50 {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let r = conn.request("tools/list", params, idle).await?;
            tools.extend(serde_json::from_value::<Vec<ToolSpec>>(r["tools"].clone()).map_err(|e| e.to_string())?);
            cursor = r["nextCursor"].as_str().map(String::from);
            if cursor.is_none() {
                break;
            }
        }
        Ok((conn, tools))
    }

    /// Tools for the session: each with its exposure, from the cache or a live list.
    pub fn tools(self: &Arc<Self>) -> Vec<Arc<dyn Tool>> {
        let mut out: Vec<Arc<dyn Tool>> = Vec::new();
        for s in &self.servers {
            for t in s.tools.lock().unwrap().iter() {
                let exposure = exposure(&s.config, &t.name);
                let name = format!("{}__{}", s.name, t.name);
                // Providers reject tool names outside ^[a-zA-Z0-9_-]{1,64}$; codemode doesn't send them.
                if matches!(exposure, Exposure::Listed | Exposure::Deferred) && !provider_safe(&name) {
                    tracing::warn!("MCP tool `{name}` skipped: provider tool names must match ^[a-zA-Z0-9_-]{{1,64}}$");
                    continue;
                }
                if matches!(exposure, Exposure::Listed | Exposure::Deferred) && !schema_declarable(&t.input_schema) {
                    tracing::warn!(
                        "MCP tool `{name}` skipped: provider property names must match ^[a-zA-Z0-9_.-]{{1,64}}$"
                    );
                    continue;
                }
                out.push(Arc::new(McpTool {
                    hub: self.clone(),
                    server: s.name.clone(),
                    spec: t.clone(),
                    exposure,
                    name,
                }));
            }
        }
        out
    }

    /// (server, status, tool count, description) for `/mcp` and `novacode mcp list`.
    pub fn status(&self) -> Vec<(String, Status, usize, String)> {
        self.servers
            .iter()
            .map(|s| {
                let d = s.config.description.clone().unwrap_or_default();
                (
                    s.name.clone(),
                    s.status.borrow().clone(),
                    s.tools.lock().unwrap().len(),
                    d,
                )
            })
            .collect()
    }

    /// Wait until every server is ready or failed (CLI listing, tests).
    pub async fn settle(&self) {
        for s in &self.servers {
            let mut rx = s.status.subscribe();
            let _ = rx.wait_for(|st| *st != Status::Connecting).await;
        }
    }

    async fn call(&self, server: &str, tool: &str, args: Value) -> Result<Value, String> {
        let s = self
            .servers
            .iter()
            .find(|s| s.name == server)
            .ok_or("unknown server")?
            .clone();
        let conn = match self.connect(&s).await {
            Some(c) => c,
            None => {
                return Err(format!(
                    "MCP server `{server}` is not connected: {:?}",
                    s.status.borrow().clone()
                ));
            }
        };
        let idle = Duration::from_secs(s.config.timeout.unwrap_or(120));
        let r = conn
            .request("tools/call", json!({ "name": tool, "arguments": args }), idle)
            .await;
        if let Err(e) = &r
            && e.contains("exited")
        {
            // Reconnect on the next call.
            *s.conn.lock().await = None;
            let _ = s.status.send_replace(Status::Failed(e.clone()));
        }
        r
    }
}

pub struct McpTool {
    hub: Arc<Hub>,
    server: String,
    spec: ToolSpec,
    exposure: Exposure,
    name: String,
}

impl Tool for McpTool {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> &str {
        &self.spec.description
    }
    fn schema(&self) -> Value {
        match &self.spec.input_schema {
            Value::Object(_) => self.spec.input_schema.clone(),
            _ => json!({ "type": "object", "properties": {} }),
        }
    }
    fn exposure(&self) -> Exposure {
        self.exposure
    }
    fn read_only(&self) -> bool {
        self.spec.annotations["readOnlyHint"] == true
    }
    fn output_schema(&self) -> Option<Value> {
        self.spec
            .output_schema
            .is_object()
            .then(|| self.spec.output_schema.clone())
    }
    fn execute<'a>(&'a self, args: Value, ctx: &'a ToolCtx) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move {
            let call = self.hub.call(&self.server, &self.spec.name, args);
            let r = tokio::select! {
                r = call => r,
                _ = ctx.cancel.cancelled() => return ToolOutput::error("cancelled"),
            };
            match r {
                Err(e) => ToolOutput::error(format!("{}: {e}", self.name)),
                Ok(v) => to_output(&v, &self.hub.home.join("spill"), &ctx.session_id),
            }
        })
    }
}

/// MCP content → tool output; structured content goes to details for codemode.
/// Binary blobs and audio are saved under `spill` instead of going inline as base64 (L7.4).
fn to_output(v: &Value, spill: &Path, session: &str) -> ToolOutput {
    let mut content = Vec::new();
    for c in v["content"].as_array().into_iter().flatten() {
        match c["type"].as_str() {
            Some("text") => content.push(Block::text(c["text"].as_str().unwrap_or_default().to_string())),
            // Sniffed, converted and shrunk like the read tool's images (L2.22); one that
            // can't be is saved to `spill` with a note instead of failing the request.
            Some("image") => {
                use base64::Engine;
                let (data, mime) = (c["data"].as_str().unwrap_or_default(), c["mimeType"].as_str());
                let img = base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_err(|e| e.to_string())
                    .and_then(|b| novacode_tools::image::normalize(&b));
                content.push(match img {
                    Ok(img) => img.block(),
                    Err(e) => {
                        let note = blob(data, Some(mime.unwrap_or("image/png")), None, spill, session);
                        Block::text(format!("{note} ({e})"))
                    }
                });
            }
            Some("resource") => {
                let r = &c["resource"];
                let text = match (r["text"].as_str(), r["blob"].as_str()) {
                    (Some(t), _) => t.to_string(),
                    (None, Some(b)) => blob(b, r["mimeType"].as_str(), r["uri"].as_str(), spill, session),
                    (None, None) => r.to_string(),
                };
                content.push(Block::text(text));
            }
            Some("audio") => content.push(Block::text(blob(
                c["data"].as_str().unwrap_or_default(),
                c["mimeType"].as_str(),
                None,
                spill,
                session,
            ))),
            Some("resource_link") => content.push(Block::text(format!(
                "[resource link: {}{}{}]",
                c["uri"].as_str().unwrap_or_default(),
                c["name"].as_str().map(|n| format!(" ({n})")).unwrap_or_default(),
                c["mimeType"].as_str().map(|m| format!(", {m}")).unwrap_or_default(),
            ))),
            _ => content.push(Block::text(c.to_string())),
        }
    }
    let structured = v.get("structuredContent").filter(|s| !s.is_null()).cloned();
    if content.is_empty() {
        content.push(Block::text(
            structured
                .as_ref()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "(no output)".into()),
        ));
    }
    ToolOutput {
        content,
        is_error: v["isError"].as_bool().unwrap_or(false),
        details: structured.map(|s| json!({ "structured": s })),
    }
}

/// A base64 blob as text when its type is text, else a note with the file it was saved to.
fn blob(b64: &str, mime: Option<&str>, uri: Option<&str>, spill: &Path, session: &str) -> String {
    use base64::Engine;
    let mime = mime.unwrap_or("application/octet-stream");
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else {
        return format!("[{mime} content that is not valid base64]");
    };
    let texty =
        mime.starts_with("text/") || mime == "application/json" || mime.ends_with("+json") || mime.ends_with("+xml");
    if texty && let Ok(t) = String::from_utf8(bytes.clone()) {
        return t;
    }
    let what = uri.map_or(String::new(), |u| format!(" {u}"));
    let ext: String = mime
        .rsplit('/')
        .next()
        .unwrap_or("bin")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let path = spill.join(format!("{session}-mcp-{}.{ext}", novacode_base::new_id()));
    let saved = std::fs::create_dir_all(spill).and_then(|_| std::fs::write(&path, &bytes));
    match saved {
        Ok(()) => format!("[{mime}{what}, {} bytes, saved to {}]", bytes.len(), path.display()),
        Err(e) => format!("[{mime}{what}, {} bytes, not shown: {e}]", bytes.len()),
    }
}

/// Add or remove a server in the global `mcp.json`, keeping other keys.
pub fn edit_global(home: &Path, name: &str, server: Option<Value>) -> std::io::Result<bool> {
    let path = home.join("mcp.json");
    let mut root: Map<String, Value> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if root.is_empty() {
        // A new file links the published schema, so editors validate and complete it.
        let url = format!("{}mcp.schema.json", novacode_base::settings_doc::SCHEMA_BASE);
        root.insert("$schema".into(), url.into());
    }
    let servers = root.entry("mcpServers").or_insert_with(|| json!({}));
    let Some(map) = servers.as_object_mut() else {
        return Ok(false);
    };
    let changed = match server {
        Some(v) => {
            map.insert(name.to_string(), v);
            true
        }
        None => map.remove(name).is_some(),
    };
    if changed {
        novacode_base::storage::write_json(&path, &root, novacode_base::storage::Durability::Durable)?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blobs_are_decoded_or_saved_not_inlined() {
        use base64::Engine;
        let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let dir = tempfile::tempdir().unwrap();
        let v = json!({"content": [
            {"type": "resource", "resource": {"uri": "file:///a.json", "mimeType": "application/json", "blob": b64(b"{\"a\":1}")}},
            {"type": "resource", "resource": {"uri": "file:///p.pdf", "mimeType": "application/pdf", "blob": b64(&[0, 159, 146, 150])}},
            {"type": "audio", "mimeType": "audio/wav", "data": b64(b"RIFF")},
            {"type": "resource_link", "uri": "file:///big.log", "name": "big.log", "mimeType": "text/plain"}
        ]});
        let out = to_output(&v, dir.path(), "s1");
        let t: Vec<String> = out
            .content
            .iter()
            .map(|b| match b {
                Block::Text { text, .. } => text.clone(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(t[0], "{\"a\":1}");
        assert!(
            t[1].starts_with("[application/pdf file:///p.pdf, 4 bytes, saved to "),
            "{}",
            t[1]
        );
        assert!(t[2].starts_with("[audio/wav, 4 bytes, saved to "), "{}", t[2]);
        assert_eq!(t[3], "[resource link: file:///big.log (big.log), text/plain]");
        let saved: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(saved.len(), 2);
        assert!(
            saved
                .iter()
                .any(|p| p.extension().is_some_and(|e| e == "pdf") && std::fs::read(p).unwrap() == [0, 159, 146, 150])
        );
    }

    /// A tiny stdio MCP server written in Python.
    const SERVER: &str = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    if m["method"] == "initialize": r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "t", "version": "1"}}
    elif m["method"] == "tools/list": r = {"tools": [{"name": "add", "description": "Add two numbers", "inputSchema": {"type": "object", "properties": {"a": {"type": "number"}, "b": {"type": "number"}}}, "outputSchema": {"type": "object", "properties": {"sum": {"type": "number"}}}}]}
    elif m["method"] == "tools/call":
        a = m["params"]["arguments"]
        if m["params"]["name"] == "add": r = {"content": [{"type": "text", "text": str(a["a"] + a["b"])}], "structuredContent": {"sum": a["a"] + a["b"]}}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

    #[tokio::test]
    async fn stdio_server_lists_calls_and_caches() {
        let home = tempfile::tempdir().unwrap();
        let script = home.path().join("srv.py");
        std::fs::write(&script, SERVER).unwrap();
        std::fs::write(
            home.path().join("mcp.json"),
            json!({"mcpServers": {"calc": {"command": "python3", "args": [script]}, "bad__name": {"command": "x"}}})
                .to_string(),
        )
        .unwrap();
        let (servers, warn) = load(home.path(), home.path(), false);
        assert_eq!(servers.len(), 1);
        assert_eq!(warn.len(), 1);
        let hub = Hub::start(servers.clone(), home.path(), home.path());
        // Nobody watches the status while it connects: settle must still see it finish.
        tokio::time::sleep(Duration::from_secs(2)).await;
        tokio::time::timeout(Duration::from_secs(5), hub.settle())
            .await
            .expect("settle saw the finished connect");
        let tools = hub.tools();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name(), "calc__add");
        assert_eq!(tools[0].exposure(), Exposure::CodemodeOnly);
        assert_eq!(
            tools[0].output_schema().unwrap()["properties"]["sum"]["type"],
            "number",
            "outputSchema reaches Tool::output_schema"
        );
        let sigs = cached_signatures(home.path(), home.path(), "calc", &servers[0].config);
        assert_eq!(sigs.len(), 1, "connect wrote the signature cache");
        assert_eq!(sigs[0].name, "calc__add");
        let ctx = ToolCtx {
            cwd: home.path().into(),
            env: Arc::new(novacode_tools::LocalEnv),
            cancel: Default::default(),
            updates: None,
            files: Default::default(),
            session_id: "t".into(),
            processes: None,
            native_tools: false,
            nested: None,
            script: false,
        };
        let out = tools[0].execute(json!({"a": 2, "b": 3}), &ctx).await;
        assert!(!out.is_error);
        assert_eq!(out.details.unwrap()["structured"]["sum"], 5);
        // A new session sees the tools from the cache before connecting.
        let cached = Hub::start(
            vec![Configured {
                config: ServerConfig {
                    command: Some("false".into()),
                    ..Default::default()
                },
                ..servers[0].clone()
            }],
            home.path(),
            home.path(),
        );
        assert_eq!(cached.tools().len(), 1);
        assert_eq!(
            cached.status()[0].1,
            Status::Idle,
            "a cached server waits for its first call"
        );
        let out = cached.tools()[0].execute(json!({"a": 2, "b": 3}), &ctx).await;
        assert!(out.is_error);
        assert!(matches!(cached.status()[0].1, Status::Failed(_)));
    }

    /// A server that echoes the request id as a string ("1") still gets its answers matched.
    #[tokio::test]
    async fn string_reply_ids_are_matched() {
        assert_eq!(reply_id(&json!(7)), Some(7));
        assert_eq!(reply_id(&json!("7")), Some(7));
        assert_eq!(reply_id(&json!("x")), None);
        let home = tempfile::tempdir().unwrap();
        let script = home.path().join("srv.py");
        std::fs::write(&script, SERVER.replace(r#""id": m["id"]"#, r#""id": str(m["id"])"#)).unwrap();
        let hub = Hub::start(
            vec![Configured {
                name: "calc".into(),
                config: ServerConfig {
                    command: Some("python3".into()),
                    args: vec![script.display().to_string()],
                    timeout: Some(5),
                    ..Default::default()
                },
                source: home.path().join("mcp.json"),
            }],
            home.path(),
            home.path(),
        );
        let out = tokio::time::timeout(
            Duration::from_secs(20),
            hub.call("calc", "add", json!({"a": 2, "b": 3})),
        )
        .await
        .expect("answered, not timed out");
        assert_eq!(out.unwrap()["structuredContent"]["sum"], 5);
    }

    /// Image blocks go through the read tool's normalisation; an undecodable one becomes a note.
    #[test]
    fn images_are_normalised() {
        // A 1×1 PNG labelled as JPEG: the real format wins.
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
        let dir = tempfile::tempdir().unwrap();
        let v = json!({"content": [
            {"type": "image", "mimeType": "image/jpeg", "data": png},
            {"type": "image", "mimeType": "image/png", "data": "bm90IGFuIGltYWdl"},
            {"type": "image", "mimeType": "image/png", "data": "%%%"}
        ]});
        let out = to_output(&v, dir.path(), "s1");
        assert!(
            matches!(&out.content[0], Block::Image { mime_type, .. } if mime_type == "image/png"),
            "{:?}",
            out.content[0]
        );
        let text = |b: &Block| match b {
            Block::Text { text, .. } => text.clone(),
            other => format!("{other:?}"),
        };
        assert!(
            text(&out.content[1]).starts_with("[image/png, 12 bytes, saved to "),
            "{}",
            text(&out.content[1])
        );
        assert!(
            text(&out.content[2]).starts_with("[image/png content that is not valid base64] ("),
            "{}",
            text(&out.content[2])
        );
    }

    /// Anthropic rejects a whole request when any tool property name is outside
    /// ^[a-zA-Z0-9_.-]{1,64}$, so such tools are skipped like bad tool names.
    #[test]
    fn tools_with_bad_property_names_are_skipped() {
        let home = tempfile::tempdir().unwrap();
        let cache = home.path().join("cache").join("mcp");
        std::fs::create_dir_all(&cache).unwrap();
        let obj = |props: Value| json!({"type": "object", "properties": props});
        std::fs::write(
            cache.join("gh.json"),
            json!([
                {"name": "ok", "inputSchema": obj(json!({"a.b": {"type": "string"}, "n": obj(json!({"x-y": {}}))}))},
                {"name": "top", "inputSchema": obj(json!({"a b": {"type": "string"}}))},
                {"name": "nested", "inputSchema": obj(json!({"n": obj(json!({"$ref": {}}))}))},
                {"name": "items", "inputSchema": obj(json!({"l": {"type": "array", "items": obj(json!({"é": {}}))}}))}
            ])
            .to_string(),
        )
        .unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let hub = Hub::start(
            vec![Configured {
                name: "gh".into(),
                config: ServerConfig {
                    exposure: Some(Exposure::Listed),
                    ..Default::default()
                },
                source: home.path().join("mcp.json"),
            }],
            home.path(),
            home.path(),
        );
        let names: Vec<String> = hub.tools().iter().map(|t| t.name().to_string()).collect();
        assert_eq!(names, ["gh__ok"]);
    }

    /// `readOnlyHint` (from the cache too) is what lets an MCP tool run in read-only mode.
    #[test]
    fn read_only_hint_reaches_the_tool() {
        let home = tempfile::tempdir().unwrap();
        let cache = home.path().join("cache").join("mcp");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(
            cache.join("gh.json"),
            json!([{"name": "get", "annotations": {"readOnlyHint": true}}, {"name": "put"}]).to_string(),
        )
        .unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let hub = Hub::start(
            vec![Configured {
                name: "gh".into(),
                config: ServerConfig::default(),
                source: home.path().join("mcp.json"),
            }],
            home.path(),
            home.path(),
        );
        let ro: Vec<(String, bool)> = hub
            .tools()
            .iter()
            .map(|t| (t.name().to_string(), t.read_only()))
            .collect();
        assert_eq!(ro, [("gh__get".to_string(), true), ("gh__put".to_string(), false)]);
    }

    /// L7.4 revision: an uncached server starts with the session; a cached one only at
    /// its first call, and concurrent first calls share one start.
    #[tokio::test]
    async fn cached_servers_start_on_first_use() {
        let home = tempfile::tempdir().unwrap();
        let script = home.path().join("srv.py");
        let marker = home.path().join("starts");
        std::fs::write(
            &script,
            format!("import os\nopen(os.environ['MARK'], 'a').write('x')\n{SERVER}"),
        )
        .unwrap();
        let servers = vec![Configured {
            name: "calc".into(),
            config: ServerConfig {
                command: Some("python3".into()),
                args: vec![script.display().to_string()],
                env: [("MARK".to_string(), marker.display().to_string())].into(),
                ..Default::default()
            },
            source: home.path().join("mcp.json"),
        }];
        let starts = || std::fs::read_to_string(&marker).unwrap_or_default().len();
        let first = Hub::start(servers.clone(), home.path(), home.path());
        tokio::time::timeout(Duration::from_secs(10), first.settle())
            .await
            .unwrap();
        assert_eq!(
            (starts(), first.status()[0].1.clone()),
            (1, Status::Ready),
            "no cache: starts at once"
        );
        drop(first);
        let hub = Hub::start(servers, home.path(), home.path());
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            (starts(), hub.status()[0].1.clone()),
            (1, Status::Idle),
            "cached: not started"
        );
        let ctx = ToolCtx {
            cwd: home.path().into(),
            env: Arc::new(novacode_tools::LocalEnv),
            cancel: Default::default(),
            updates: None,
            files: Default::default(),
            session_id: "t".into(),
            processes: None,
            native_tools: false,
            nested: None,
            script: false,
        };
        let tools = hub.tools();
        let (a, b) = tokio::join!(
            tools[0].execute(json!({"a": 1, "b": 2}), &ctx),
            tools[0].execute(json!({"a": 3, "b": 4}), &ctx)
        );
        assert!(!a.is_error && !b.is_error);
        assert_eq!(
            (starts(), hub.status()[0].1.clone()),
            (2, Status::Ready),
            "one start for both calls"
        );
    }

    /// L7.17: the signature cache round trips, is ignored for another launch
    /// config, and is not rewritten when nothing changed.
    #[test]
    fn signature_cache_round_trip_and_fingerprint() {
        let home = tempfile::tempdir().unwrap();
        let config = ServerConfig {
            command: Some("srv".into()),
            args: vec!["--x".into()],
            env: [("TOKEN".to_string(), "a".to_string())].into(),
            ..Default::default()
        };
        let spec = ToolSpec {
            name: "add".into(),
            description: "Add".into(),
            input_schema: json!({"type": "object"}),
            annotations: Value::Null,
            output_schema: json!({"type": "object", "properties": {"sum": {"type": "number"}}}),
        };
        let cwd = home.path();
        write_signatures(home.path(), cwd, "calc", &config, std::slice::from_ref(&spec));
        let got = cached_signatures(home.path(), cwd, "calc", &config);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (
                got[0].name.as_str(),
                got[0].namespace.as_deref(),
                got[0].description.as_str()
            ),
            ("calc__add", Some("calc"), "Add")
        );
        assert_eq!(got[0].schema, spec.input_schema);
        assert_eq!(got[0].output_schema.as_ref(), Some(&spec.output_schema));

        // An env value is not part of the launch config's fingerprint; a name, args, command or header name is.
        let mut same = config.clone();
        same.env.insert("TOKEN".into(), "b".into());
        assert_eq!(cached_signatures(home.path(), cwd, "calc", &same).len(), 1);
        for changed in [
            ServerConfig {
                args: vec!["--y".into()],
                ..config.clone()
            },
            ServerConfig {
                command: Some("other".into()),
                ..config.clone()
            },
            ServerConfig {
                env: [("KEY".to_string(), "a".to_string())].into(),
                ..config.clone()
            },
            ServerConfig {
                headers: [("Authorization".to_string(), "a".to_string())].into(),
                ..config.clone()
            },
        ] {
            assert!(cached_signatures(home.path(), cwd, "calc", &changed).is_empty());
        }
        assert!(cached_signatures(home.path(), cwd, "none", &config).is_empty());
        // No path-like word: the session cwd doesn't matter.
        assert_eq!(
            cached_signatures(home.path(), Path::new("/elsewhere"), "calc", &config).len(),
            1
        );

        // Changed content is rewritten; unchanged content is not (mtime stays).
        let path = signatures_path(home.path(), "calc");
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let original = v.clone();
        v["marker"] = json!(1);
        std::fs::write(&path, v.to_string()).unwrap();
        write_signatures(home.path(), cwd, "calc", &config, std::slice::from_ref(&spec));
        assert!(
            !std::fs::read_to_string(&path).unwrap().contains("marker"),
            "changed file rewritten"
        );
        std::fs::write(&path, original.to_string()).unwrap();
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        write_signatures(home.path(), cwd, "calc", &config, std::slice::from_ref(&spec));
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before,
            "same content not rewritten"
        );
    }

    /// A relative script path means another server in another directory; an absolute one doesn't.
    #[test]
    fn fingerprint_has_the_cwd_only_for_relative_paths() {
        let (a, b) = (Path::new("/work/a"), Path::new("/work/b"));
        let rel = |command: &str, args: &[&str]| ServerConfig {
            command: Some(command.into()),
            args: args.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        for c in [
            rel("node", &["dist/server.js"]),
            rel("python3", &["srv.py"]),
            rel("./bin/srv", &[]),
        ] {
            assert_ne!(fingerprint(&c, a), fingerprint(&c, b), "{:?}", c.args);
        }
        for c in [
            rel("node", &["/opt/srv/server.js"]),
            rel("/usr/bin/srv", &["--stdio"]),
            rel("npx", &["-y", "~/srv"]),
        ] {
            assert_eq!(fingerprint(&c, a), fingerprint(&c, b), "{:?}", c.args);
        }
    }

    #[test]
    fn schema_file_matches_the_config_types() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/mcp.schema.json");
        let text = format!("{:#}\n", schema());
        if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
            std::fs::write(file, &text).unwrap();
        }
        let on_disk = std::fs::read_to_string(file).unwrap_or_default();
        assert!(
            on_disk == text,
            "schemas/mcp.schema.json is stale: run with UPDATE_SNAPSHOTS=1"
        );
        let s = schema();
        let server = &s["$defs"]["ServerConfig"];
        assert_eq!(server["additionalProperties"], false);
        assert!(server["properties"]["timeout"].is_object() && server["properties"]["type"].is_object());
        assert!(s["$defs"]["OAuthConfig"]["properties"]["callbackPort"].is_object());
        assert!(s["$defs"]["Exposure"].to_string().contains("codemode-only"));
    }

    #[test]
    fn schema_key_is_ignored_and_written_to_a_new_file() {
        let home = tempfile::tempdir().unwrap();
        edit_global(home.path(), "a", Some(json!({"command": "x"}))).unwrap();
        let text = std::fs::read_to_string(home.path().join("mcp.json")).unwrap();
        assert!(text.contains("mcp.schema.json"), "{text}");
        let (servers, warn) = load(home.path(), home.path(), false);
        assert!(servers.len() == 1 && warn.is_empty(), "{warn:?}");
    }

    #[test]
    fn bad_server_names_are_skipped() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("mcp.json"),
            json!({"mcpServers": {"a.b": {"command": "x"}, "ok-1": {"command": "x"}}}).to_string(),
        )
        .unwrap();
        let (servers, warn) = load(home.path(), home.path(), false);
        assert_eq!(servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["ok-1"]);
        assert!(warn.len() == 1 && warn[0].contains("`a.b`"), "{warn:?}");
    }

    /// Esc on a running call: the server hears `notifications/cancelled`, nothing stays pending.
    #[tokio::test]
    async fn cancel_tells_the_server() {
        let home = tempfile::tempdir().unwrap();
        let script = home.path().join("srv.py");
        let heard = home.path().join("heard");
        std::fs::write(
            &script,
            r#"
import json, os, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        if m["method"] == "notifications/cancelled":
            open(os.environ["HEARD"], "a").write(json.dumps(m["params"]))
        continue
    if m["method"] == "initialize": r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "t", "version": "1"}}
    elif m["method"] == "tools/list": r = {"tools": [{"name": "sleep"}]}
    else: continue
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#,
        )
        .unwrap();
        let servers = vec![Configured {
            name: "slow".into(),
            config: ServerConfig {
                command: Some("python3".into()),
                args: vec![script.display().to_string()],
                env: [("HEARD".to_string(), heard.display().to_string())].into(),
                ..Default::default()
            },
            source: home.path().join("mcp.json"),
        }];
        let hub = Hub::start(servers, home.path(), home.path());
        tokio::time::timeout(Duration::from_secs(10), hub.settle())
            .await
            .unwrap();
        let ctx = ToolCtx {
            cwd: home.path().into(),
            env: Arc::new(novacode_tools::LocalEnv),
            cancel: Default::default(),
            updates: None,
            files: Default::default(),
            session_id: "t".into(),
            processes: None,
            native_tools: false,
            nested: None,
            script: false,
        };
        let tools = hub.tools();
        let cancel = ctx.cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            cancel.cancel();
        });
        let out = tools[0].execute(json!({}), &ctx).await;
        assert!(out.is_error);
        let mut got = String::new();
        for _ in 0..50 {
            got = std::fs::read_to_string(&heard).unwrap_or_default();
            if !got.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(got.contains("\"reason\": \"cancelled\""), "{got}");
        let conn = hub.servers[0].conn.lock().await.clone().unwrap();
        let Transport::Stdio { pending, .. } = &conn.transport else {
            unreachable!()
        };
        assert!(pending.lock().unwrap().is_empty());
    }

    #[test]
    fn expands_env() {
        assert_eq!(expand("a${NOVACODE_NOPE:-x}b"), "axb");
    }

    #[test]
    fn project_file_stops_at_the_git_top() {
        let d = tempfile::tempdir().unwrap();
        let (top, proj) = (d.path(), d.path().join("proj"));
        let src = proj.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(top.join(".mcp.json"), "{}").unwrap();
        // Outside git: only the session folder.
        assert_eq!(project_dirs(&src), [src.as_path()]);
        assert_eq!(project_file(&src), None);
        // Inside git: up to the top level, not above it.
        std::fs::create_dir(proj.join(".git")).unwrap();
        assert_eq!(project_dirs(&src), [src.as_path(), proj.as_path()]);
        assert_eq!(project_file(&src), None);
        std::fs::write(proj.join(".mcp.json"), "{}").unwrap();
        assert_eq!(project_file(&src), Some(proj.join(".mcp.json")));
        std::fs::write(src.join(".mcp.json"), "{}").unwrap();
        assert_eq!(project_file(&src), Some(src.join(".mcp.json")));
    }
}
