//! OSC 7577 Program Resume Protocol (L8.4, pi 1.7.0): in a terminal that sets
//! `OSC7577_TOKEN`, the window tells the terminal which command brings its session back
//! after the terminal restarts. Reports carry a MAC over the terminal's token, so output
//! that only passes through (`cat`, logs) can't register commands.
//! Spec: <https://www.superlogical.com/rex/docs/build/program-resume>

use base64::Engine;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

const TOKEN_ENV: &str = "OSC7577_TOKEN";
/// Limits every terminal accepts; a longer report is replaced by a clear.
const MAX_BYTES: usize = 2048;
const MAX_ARGV: usize = 64;

static TOKEN: OnceLock<String> = OnceLock::new();
static REPORTER: OnceLock<Mutex<Reporter>> = OnceLock::new();

/// Take the token out of this process's environment, so no child (shell, MCP server,
/// subagent) can replace our command or register one that runs with the user's rights.
/// Call first in `main`, before any thread exists.
#[allow(unsafe_code)]
pub fn take_token() {
    let Some(t) = std::env::var(TOKEN_ENV).ok() else { return };
    // SAFETY: no other thread exists yet, so nothing reads the environment concurrently.
    unsafe { std::env::remove_var(TOKEN_ENV) };
    if !t.is_empty() {
        let _ = TOKEN.set(t);
    }
}

/// For `/restart`'s exec: the same process (same pid) takes the token again.
pub fn token_env() -> Option<(&'static str, &'static str)> {
    TOKEN.get().map(|t| (TOKEN_ENV, t.as_str()))
}

/// Interactive mode only: start reporting (no-op without a token).
pub fn enable(home: &Path) {
    let Some(token) = TOKEN.get() else { return };
    let _ = REPORTER.set(Mutex::new(Reporter {
        token: token.clone(),
        home: home_arg(home),
        flags: resume_flags(std::env::args().skip(1)),
        reported: None,
    }));
}

/// Report session `id` (its file `file`) if the command changed; written between frames.
pub fn report(id: &str, file: Option<&Path>) {
    if let Some(r) = REPORTER.get() {
        r.lock().unwrap().report(id, file, false);
    }
}

/// Report once the session has a file to resume (a new session writes it on its first message).
pub fn report_if_none(id: &str, file: Option<&Path>) {
    if let Some(r) = REPORTER.get() {
        r.lock().unwrap().report(id, file, true);
    }
}

/// The user quit: the terminal must not bring the session back. Called after the TUI left.
pub fn clear() {
    let Some(r) = REPORTER.get() else { return };
    let mut r = r.lock().unwrap();
    if r.reported.is_some() {
        r.send(None);
        novacode_tui::term::flush_raw(&mut std::io::stdout());
    }
}

struct Reporter {
    token: String,
    /// `NOVACODE_HOME=<dir>` when not the default home.
    home: Option<String>,
    flags: Vec<String>,
    /// The command the terminal holds for this process; `None` when none.
    reported: Option<(Vec<String>, String)>,
}

impl Reporter {
    fn report(&mut self, id: &str, file: Option<&Path>, only_if_none: bool) {
        if only_if_none && self.reported.is_some() {
            return;
        }
        // Nothing to resume until the session file exists.
        let cwd = std::env::current_dir().ok().and_then(|d| d.to_str().map(String::from));
        let cmd = file
            .filter(|f| f.exists())
            .zip(cwd)
            .map(|(_, cwd)| (argv(id, self.home.as_deref(), &self.flags), cwd));
        if cmd != self.reported {
            self.send(cmd);
        }
    }

    fn send(&mut self, cmd: Option<(Vec<String>, String)>) {
        let s = Sender {
            token: &self.token,
            pid: std::process::id(),
            time: novacode_core::session::now_ms() / 1000,
        };
        // A command the protocol can't carry is cleared, so an older one isn't resumed instead.
        let seq = cmd
            .as_ref()
            .and_then(|(a, cwd)| format_report(a, Some(cwd), &s))
            .unwrap_or_else(|| format_clear(&s));
        novacode_tui::term::queue_raw(&seq);
        self.reported = cmd;
    }
}

struct Sender<'a> {
    token: &'a str,
    pid: u32,
    /// Seconds since the epoch; terminals ignore reports far from their clock.
    time: u64,
}

/// `novacode -r <id>` plus the restricting flags as typed; `env NOVACODE_HOME=… ` first
/// for a non-default home.
fn argv(id: &str, home: Option<&str>, flags: &[String]) -> Vec<String> {
    let mut a: Vec<String> = home.map(|h| vec!["env".into(), h.into()]).unwrap_or_default();
    a.extend(["novacode".into(), "-r".into(), id.into()]);
    a.extend(flags.iter().cloned());
    a
}

fn home_arg(home: &Path) -> Option<String> {
    let default = novacode_base::platform::home().map(|h| h.join(".novacode"));
    if default.as_deref() == Some(home) {
        return None;
    }
    let abs = std::path::absolute(home).ok()?;
    Some(format!("NOVACODE_HOME={}", abs.to_str()?))
}

/// The flags that limit what the session may do, with their values, as typed: without
/// them a resumed session would have other tools, or more access, than the one that ran.
/// Not `--trust` (it grants), not secrets (`--api-key`), not the session pickers.
fn resume_flags(args: impl IntoIterator<Item = String>) -> Vec<String> {
    const VALUE: &[&str] = &["-m", "--model", "--mode", "--profile", "--agent", "--tools", "--mcp"];
    const BARE: &[&str] = &["--no-context-files"];
    let mut out = Vec::new();
    let mut value = false;
    for a in args {
        if std::mem::take(&mut value) {
            out.push(a);
            continue;
        }
        if a == "--" {
            break;
        }
        let joined = VALUE
            .iter()
            .any(|f| a.starts_with(&format!("{f}=")) || *f == "-m" && a.starts_with("-m") && a.len() > 2);
        value = VALUE.contains(&a.as_str());
        if value || joined || BARE.contains(&a.as_str()) {
            out.push(a);
        }
    }
    out
}

/// A report of `argv` run in `cwd`, as pi's `formatProgramResume`; `None` when the
/// protocol can't carry it (control characters, a relative program or cwd, over the limits).
fn format_report(argv: &[String], cwd: Option<&str>, s: &Sender) -> Option<String> {
    let program = argv.first()?;
    if argv.len() > MAX_ARGV {
        return None;
    }
    let bare = !program.is_empty() && !program.starts_with('-') && !program.contains(['/', '\\']);
    if !bare && !Path::new(program).is_absolute() {
        return None;
    }
    if cwd.is_some_and(|c| !Path::new(c).is_absolute() || has_control(c)) || argv.iter().any(|a| has_control(a)) {
        return None;
    }
    let b64 = |t: &str| base64::engine::general_purpose::STANDARD.encode(t);
    let mut pairs = vec![format!(
        "argv={}",
        argv.iter().map(|a| b64(a)).collect::<Vec<_>>().join(",")
    )];
    if let Some(c) = cwd {
        pairs.push(format!("cwd={}", b64(c)));
    }
    Some(format_seq(&pairs, s)).filter(|q| q.len() <= MAX_BYTES)
}

/// A report that removes this process's command.
fn format_clear(s: &Sender) -> String {
    format_seq(&["clear=1".into()], s)
}

fn format_seq(pairs: &[String], s: &Sender) -> String {
    let body = format!("pid={}:time={}:{}", s.pid, s.time, pairs.join(":"));
    // Plain SHA-256 with the token last, not an HMAC: the spec's choice, so shell scripts can report.
    let mac = Sha256::digest(format!("{body}:{}", s.token));
    format!("\x1b]7577;{body}:mac={mac:x}\x1b\\")
}

fn has_control(t: &str) -> bool {
    t.chars().any(|c| c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    const S: Sender = Sender {
        token: "tok",
        pid: 42,
        time: 1_700_000_000,
    };

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// The expected sequences are pi's `formatProgramResume`/`formatProgramResumeClear` output for the same input.
    // Unix paths: `/home/u/proj` isn't absolute on Windows.
    #[cfg(unix)]
    #[test]
    fn formats_like_pi() {
        let a = strings(&["novacode", "-r", "abc", "--tools", "read,grep"]);
        assert_eq!(
            format_report(&a, Some("/home/u/proj"), &S).unwrap(),
            "\x1b]7577;pid=42:time=1700000000:argv=bm92YWNvZGU=,LXI=,YWJj,LS10b29scw==,cmVhZCxncmVw:cwd=L2hvbWUvdS9wcm9q:mac=6960b0fcd10210d1d8719043aa7e5f472e0d1ad123c7e7e1fe863939ee8f714c\x1b\\"
        );
        assert_eq!(
            format_clear(&S),
            "\x1b]7577;pid=42:time=1700000000:clear=1:mac=a428619d37837bde248f450f969bbef96a1d4341277000818c6e70193f4257f1\x1b\\"
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuses_what_the_protocol_cannot_carry() {
        let ok = strings(&["novacode", "-r", "abc"]);
        assert!(format_report(&ok, Some("rel/dir"), &S).is_none());
        assert!(format_report(&strings(&["./novacode"]), None, &S).is_none());
        assert!(format_report(&strings(&["novacode", "a\nb"]), None, &S).is_none());
        assert!(format_report(&vec!["x".to_string(); 65], None, &S).is_none());
        assert!(format_report(&strings(&["novacode", &"x".repeat(2000)]), None, &S).is_none());
        assert!(format_report(&strings(&["/usr/bin/novacode"]), None, &S).is_some());
    }

    #[test]
    fn keeps_restricting_flags_as_typed() {
        let args = strings(&[
            "-m",
            "claude/opus",
            "--trust",
            "--tools",
            "read,grep",
            "--api-key",
            "sk",
            "-c",
            "--profile=scout",
            "-mfoo",
            "--no-context-files",
            "--mode",
            "ask",
            "fix it",
            "--",
            "--mcp",
            "x",
        ]);
        assert_eq!(
            resume_flags(args),
            strings(&[
                "-m",
                "claude/opus",
                "--tools",
                "read,grep",
                "--profile=scout",
                "-mfoo",
                "--no-context-files",
                "--mode",
                "ask"
            ])
        );
    }

    #[test]
    fn command_resumes_by_id_with_home_and_flags() {
        let flags = strings(&["--mode", "ask"]);
        assert_eq!(
            argv("abc", None, &flags),
            strings(&["novacode", "-r", "abc", "--mode", "ask"])
        );
        assert_eq!(
            argv("abc", Some("NOVACODE_HOME=/h"), &[]),
            strings(&["env", "NOVACODE_HOME=/h", "novacode", "-r", "abc"])
        );
    }
}
