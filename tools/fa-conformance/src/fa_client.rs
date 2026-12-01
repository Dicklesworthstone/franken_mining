//! Subprocess harness for `fa`, `fad`, and `fa-verify`, plus continuous `FA-ACC-01` robot
//! envelope and exit-dictionary verification across every live invocation.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::json::{JsonVal, parse_json};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Required top-level keys of the FrankenAccounting v1 robot NDJSON envelope (`FA-ACC-01`).
pub const FA_ENVELOPE_KEYS: [&str; 9] = [
    "authority",
    "book",
    "certificate",
    "coordinate",
    "data",
    "event",
    "next_actions",
    "v",
    "warnings",
];

/// Valid FA process exit codes (`0`, `2..=8`; exit `1` is forbidden by `FA-ACC-01`).
pub fn is_valid_fa_exit(code: i32) -> bool {
    code == 0 || (2..=8).contains(&code)
}

/// Drop-guarded temporary directory with canonicalized path (critical on macOS where
/// `/var/folders` symlinks to `/private/var/folders`, which `fad --files-root` enforces).
pub struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    pub fn new(prefix: &str) -> Result<Self, String> {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = fs::canonicalize(std::env::temp_dir())
            .map_err(|e| format!("canonicalize temp root: {e}"))?;
        Self::create(root.join(format!(
            "fmine_fa_conf_{prefix}_{}_{}",
            std::process::id(),
            seq
        )))
    }

    fn create(path: PathBuf) -> Result<Self, String> {
        // Own the directory only if we created it. A reused PID can collide with a prior book.
        fs::create_dir(&path).map_err(|e| format!("create temp dir {}: {e}", path.display()))?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Drop-guarded `fad` daemon process that ensures no child process leaks on error or panic.
pub struct FadGuard {
    child: Option<Child>,
    fad_bin: PathBuf,
    book_dir: PathBuf,
}

impl FadGuard {
    pub fn spawn(fad_bin: &Path, book_dir: &Path, files_root: &Path) -> Result<Self, String> {
        let child = Command::new(fad_bin)
            .args(["serve", "--book"])
            .arg(book_dir)
            .arg("--files-root")
            .arg(files_root)
            .arg("--json")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn fad {}: {e}", fad_bin.display()))?;
        let mut guard = Self {
            child: Some(child),
            fad_bin: fad_bin.to_path_buf(),
            book_dir: book_dir.to_path_buf(),
        };
        guard.wait_ready()?;
        Ok(guard)
    }

    fn wait_ready(&mut self) -> Result<(), String> {
        let expected_pid = self
            .child
            .as_ref()
            .map(|c| i64::from(c.id()))
            .ok_or_else(|| "missing fad child handle".to_string())?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let sock = self.book_dir.join("fad.sock");
        while Instant::now() < deadline {
            if let Some(child) = self.child.as_mut()
                && let Ok(Some(status)) = child.try_wait()
            {
                return Err(format!("fad exited prematurely with status {status}"));
            }
            if sock.exists()
                && let Ok(out) = Command::new(&self.fad_bin)
                    .args(["status", "--book"])
                    .arg(&self.book_dir)
                    .arg("--json")
                    .output()
                && out.status.code() == Some(0)
            {
                let stdout = String::from_utf8_lossy(&out.stdout);
                if let Some(first_line) = stdout.lines().map(str::trim).find(|l| !l.is_empty())
                    && let Ok(ev) = parse_json(first_line)
                    && let Some(data) = ev.get("data")
                    && data.get("serving").and_then(JsonVal::as_bool) == Some(true)
                    && data.get("pid").and_then(JsonVal::as_i64) == Some(expected_pid)
                {
                    return Ok(());
                }
            }
            thread::sleep(Duration::from_millis(40));
        }
        Err(format!(
            "timed out waiting for fad (pid {expected_pid}) serving on {}",
            sock.display()
        ))
    }

    /// Hard-kills the daemon (`SIGKILL` on Unix) and reaps its exit status (`FA-ACC-12`).
    pub fn hard_kill(mut self) -> Result<(), String> {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        Ok(())
    }

    /// Gracefully stops the daemon via `fad stop` and waits for exit.
    pub fn stop(mut self) {
        let _ = Command::new(&self.fad_bin)
            .args(["stop", "--book"])
            .arg(&self.book_dir)
            .arg("--json")
            .output();
        if let Some(mut child) = self.child.take() {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
        }
    }
}

impl Drop for FadGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = Command::new(&self.fad_bin)
                .args(["stop", "--book"])
                .arg(&self.book_dir)
                .arg("--json")
                .output();
            let deadline = Instant::now() + Duration::from_millis(500);
            loop {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Captured result of one `fa`, `fad`, or `fa-verify` subprocess invocation.
#[derive(Debug, Clone)]
pub struct CmdResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub events: Vec<JsonVal>,
    pub elapsed_ms: f64,
}

impl CmdResult {
    /// Returns the `data` object of the first JSON event matching `event_name`, if any.
    pub fn event_data(&self, event_name: &str) -> Option<&JsonVal> {
        self.events.iter().find_map(|ev| {
            if ev.get("event").and_then(JsonVal::as_str) == Some(event_name) {
                ev.get("data")
            } else {
                None
            }
        })
    }

    /// Returns the first JSON event's `data` object.
    pub fn first_data(&self) -> Option<&JsonVal> {
        self.events.first().and_then(|ev| ev.get("data"))
    }

    /// Returns the refusal code (`FA-REF-NNN`) if this invocation emitted an error envelope.
    pub fn refusal_code(&self) -> Option<&str> {
        let data = self.event_data("error").or_else(|| self.first_data())?;
        if let Some(code) = data
            .get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(JsonVal::as_str)
        {
            return Some(code);
        }
        if let Some(id) = data.get("refusal_id").and_then(JsonVal::as_str) {
            return Some(id.split(':').next().unwrap_or(id));
        }
        None
    }
}

/// Cumulative `FA-ACC-01` audit state across every `fa --json` call executed in a run.
#[derive(Debug, Default, Clone)]
pub struct EnvelopeAudit {
    pub total_calls: usize,
    pub verbs_exercised: BTreeSet<String>,
    pub exit_code_counts: BTreeMap<i32, usize>,
    pub violations: Vec<String>,
}

impl EnvelopeAudit {
    pub fn record(&mut self, verb_label: &str, res: &CmdResult) {
        self.total_calls += 1;
        self.verbs_exercised.insert(verb_label.to_string());
        *self.exit_code_counts.entry(res.exit_code).or_insert(0) += 1;

        if !is_valid_fa_exit(res.exit_code) {
            self.violations.push(format!(
                "{verb_label}: forbidden exit code {} (must be 0 or 2..=8)",
                res.exit_code
            ));
        }

        let non_empty_lines: Vec<&str> = res
            .stdout
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if non_empty_lines.is_empty() {
            self.violations.push(format!(
                "{verb_label} (exit {}): empty stdout in --json mode",
                res.exit_code
            ));
            return;
        }

        let mut saw_error_event = false;
        for (idx, line) in non_empty_lines.iter().enumerate() {
            match parse_json(line) {
                Err(e) => {
                    self.violations
                        .push(format!("{verb_label} line {idx}: invalid JSON ({e})"));
                }
                Ok(val) => {
                    if val.get("event").and_then(JsonVal::as_str) == Some("error") {
                        saw_error_event = true;
                    }
                    if let Err(reason) = validate_fa_envelope(&val, res.exit_code) {
                        self.violations
                            .push(format!("{verb_label} line {idx}: {reason}"));
                    }
                }
            }
        }
        if res.exit_code != 0 && !saw_error_event {
            self.violations.push(format!(
                "{verb_label} (exit {}): non-zero exit emitted no 'error' envelope",
                res.exit_code
            ));
        }
    }
}

/// Validates one parsed `fa --json` NDJSON envelope against the v1 robot contract (`FA-ACC-01`).
pub fn validate_fa_envelope(val: &JsonVal, process_exit: i32) -> Result<(), String> {
    let Some(obj) = val.as_obj() else {
        return Err("top-level envelope is not a JSON object".to_string());
    };
    for key in FA_ENVELOPE_KEYS {
        if !obj.contains_key(key) {
            return Err(format!("missing required envelope key '{key}'"));
        }
    }
    if obj.get("v").and_then(JsonVal::as_i64) != Some(1) {
        return Err(format!("unexpected envelope version {:?}", obj.get("v")));
    }
    let Some(event) = obj.get("event").and_then(JsonVal::as_str) else {
        return Err("envelope 'event' must be a string".to_string());
    };
    if event.trim().is_empty() {
        return Err("envelope 'event' must be non-empty".to_string());
    }
    if obj.get("warnings").and_then(JsonVal::as_array).is_none() {
        return Err("envelope 'warnings' must be an array".to_string());
    }
    if obj
        .get("next_actions")
        .and_then(JsonVal::as_array)
        .is_none()
    {
        return Err("envelope 'next_actions' must be an array".to_string());
    }
    if event == "error" {
        if process_exit == 0 {
            return Err("envelope emitted event 'error' with process exit 0".to_string());
        }
        let reported_exit = obj
            .get("data")
            .and_then(|d| d.get("exit"))
            .and_then(JsonVal::as_i64);
        if reported_exit != Some(i64::from(process_exit)) {
            return Err(format!(
                "error envelope data.exit {:?} != process exit {process_exit}",
                reported_exit
            ));
        }
    }
    Ok(())
}

/// Configured paths to compiled `franken_accounting` binaries.
#[derive(Debug, Clone)]
pub struct FaBinaries {
    pub fa: PathBuf,
    pub fad: PathBuf,
    pub fa_verify: PathBuf,
}

impl FaBinaries {
    pub fn from_dir(dir: &Path) -> Result<Self, String> {
        let fa = dir.join("fa");
        let fad = dir.join("fad");
        let fa_verify = dir.join("fa-verify");
        for (name, p) in [("fa", &fa), ("fad", &fad), ("fa-verify", &fa_verify)] {
            if !p.is_file() {
                return Err(format!(
                    "required binary '{name}' not found at {}",
                    p.display()
                ));
            }
        }
        Ok(Self { fa, fad, fa_verify })
    }
}

/// Stateful subprocess runner that accumulates `FA-ACC-01` envelope checks on every `fa` call.
pub struct FaRunner {
    pub bins: FaBinaries,
    pub audit: EnvelopeAudit,
}

impl FaRunner {
    pub fn new(bins: FaBinaries) -> Self {
        Self {
            bins,
            audit: EnvelopeAudit::default(),
        }
    }

    pub fn fa_book(
        &mut self,
        book: &Path,
        args: &[&str],
        stdin_bytes: Option<&[u8]>,
    ) -> Result<CmdResult, String> {
        let mut full: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        full.push("--book".to_string());
        full.push(book.to_string_lossy().to_string());
        full.push("--json".to_string());
        let verb = verb_label(args);
        let res = exec_binary(&self.bins.fa, &full, stdin_bytes)?;
        self.audit.record(&verb, &res);
        Ok(res)
    }

    pub fn fa_global(&mut self, args: &[&str]) -> Result<CmdResult, String> {
        let mut full: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        full.push("--json".to_string());
        let verb = verb_label(args);
        let res = exec_binary(&self.bins.fa, &full, None)?;
        self.audit.record(&verb, &res);
        Ok(res)
    }

    pub fn fad_raw(&self, args: &[&str]) -> Result<CmdResult, String> {
        let full: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        exec_binary(&self.bins.fad, &full, None)
    }

    pub fn fa_verify(&self, args: &[&str]) -> Result<CmdResult, String> {
        let full: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
        exec_binary(&self.bins.fa_verify, &full, None)
    }
}

fn verb_label(args: &[&str]) -> String {
    let mut parts = Vec::new();
    for a in args {
        if a.starts_with('-') || a.contains('/') || a.contains(':') {
            break;
        }
        parts.push(*a);
        if parts.len() == 2 {
            break;
        }
    }
    if parts.is_empty() {
        "fa".to_string()
    } else {
        format!("fa {}", parts.join(" "))
    }
}

fn exec_binary(
    bin: &Path,
    args: &[String],
    stdin_bytes: Option<&[u8]>,
) -> Result<CmdResult, String> {
    let start = Instant::now();
    let mut cmd = Command::new(bin);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", bin.display()))?;
    if let Some(input) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
        && let Err(e) = stdin.write_all(input)
        && e.kind() != std::io::ErrorKind::BrokenPipe
    {
        return Err(format!("write stdin to {}: {e}", bin.display()));
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("wait {}: {e}", bin.display()))?;
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let exit_code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let mut events = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty()
            && let Ok(v) = parse_json(trimmed)
        {
            events.push(v);
        }
    }
    Ok(CmdResult {
        exit_code,
        stdout,
        stderr,
        events,
        elapsed_ms,
    })
}

pub fn write_file(path: &Path, content: &str) -> Result<String, String> {
    fs::write(path, content).map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path.to_string_lossy().to_string())
}

pub fn git_short_head(repo: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--short=8", "HEAD"])
        .output()
        .ok()?;
    if out.status.code() != Some(0) {
        return None;
    }
    let rev = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if rev.is_empty() { None } else { Some(rev) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_book_collision_preserves_existing_directory() {
        let sandbox = TempDirGuard::new("collision_test").expect("new sandbox");
        let existing = sandbox.path().join("existing-book");
        fs::create_dir(&existing).expect("existing book directory");
        let evidence = existing.join("prior-evidence");
        fs::write(&evidence, b"prior book").expect("existing book evidence");

        assert!(TempDirGuard::create(existing).is_err());
        assert_eq!(
            fs::read(evidence).expect("evidence preserved"),
            b"prior book"
        );
    }

    #[test]
    fn test_exit_dictionary_bans_exit_1() {
        assert!(is_valid_fa_exit(0));
        assert!(!is_valid_fa_exit(1));
        for code in 2..=8 {
            assert!(is_valid_fa_exit(code));
        }
        assert!(!is_valid_fa_exit(9));
        assert!(!is_valid_fa_exit(-1));
    }

    #[test]
    fn test_validate_fa_envelope_accepts_v1_and_rejects_missing_key() {
        let ok = parse_json(
            r#"{"v":1,"event":"posted","authority":{},"book":"abc","certificate":null,"coordinate":{},"data":{},"warnings":[],"next_actions":[]}"#,
        )
        .expect("json");
        assert!(validate_fa_envelope(&ok, 0).is_ok());

        let bad_exit = parse_json(
            r#"{"v":1,"event":"error","authority":{},"book":null,"certificate":null,"coordinate":null,"data":{"exit":3},"warnings":[],"next_actions":[]}"#,
        )
        .expect("json");
        assert!(validate_fa_envelope(&bad_exit, 3).is_ok());
        assert!(validate_fa_envelope(&bad_exit, 7).is_err());
        assert!(validate_fa_envelope(&bad_exit, 0).is_err());

        let missing = parse_json(r#"{"v":1,"event":"posted","data":{}}"#).expect("json");
        assert!(validate_fa_envelope(&missing, 0).is_err());

        // Non-zero exit with only non-error event must fail EnvelopeAudit.
        let mut audit = EnvelopeAudit::default();
        let non_err_line = r#"{"v":1,"event":"posted","authority":{},"book":"abc","certificate":null,"coordinate":{},"data":{},"warnings":[],"next_actions":[]}"#;
        let fake = CmdResult {
            exit_code: 3,
            stdout: non_err_line.to_string(),
            stderr: String::new(),
            events: vec![parse_json(non_err_line).expect("json")],
            elapsed_ms: 1.0,
        };
        audit.record("fa post", &fake);
        assert_eq!(audit.violations.len(), 1);
    }
}
