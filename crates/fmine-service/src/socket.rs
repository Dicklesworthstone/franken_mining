//! Bounded local Unix domain socket NDJSON IPC server and client for `fmined`
//! (`BD-119`, plan §30.3: serves `<node>/fmined.sock`).

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fmine_projection::historical_read::{HistoricalTraceQuery, parse_digest32_hex};
use fmine_runtime::obligations::ObligationKind;
use fmine_runtime::region::RegionKind;
use fmine_runtime::{HostWallClock, WallClock};
use fmine_telemetry::backpressure::DropReason;
use fmine_telemetry::segment::TelemetrySample;

use crate::node::FminedNode;
use crate::{ServiceError, escape_json};

/// Maximum accepted single IPC request line (64 KiB) preventing unbounded socket allocation.
pub const MAX_IPC_LINE_BYTES: usize = 64 * 1024;

const CLIENT_IO_TIMEOUT: Duration = Duration::from_secs(5);

fn socket_identity(metadata: &fs::Metadata) -> Option<(u64, u64)> {
    metadata
        .file_type()
        .is_socket()
        .then(|| (metadata.dev(), metadata.ino()))
}

fn socket_at(path: &Path) -> Option<(u64, u64)> {
    fs::symlink_metadata(path)
        .ok()
        .and_then(|metadata| socket_identity(&metadata))
}

/// Live Unix domain socket server wrapping a shared [`FminedNode`].
///
/// Cleans up its socket on [`Drop`] if the path still names the observed bound socket.
pub struct FminedServer {
    socket_path: PathBuf,
    socket_id: (u64, u64),
    listener: UnixListener,
    node: Arc<Mutex<FminedNode>>,
    stop_flag: Arc<AtomicBool>,
}

impl FminedServer {
    /// Binds the configured Unix socket, which defaults to `<node>/fmined.sock`.
    ///
    /// Refuses with [`ServiceError::SocketInUse`] if another live daemon is already accepting
    /// connections at `socket_path`. Removes a stale socket file only after the connection
    /// is refused and the same socket is still observed at that path.
    pub fn bind(node: Arc<Mutex<FminedNode>>) -> Result<Self, ServiceError> {
        let socket_path = {
            let guard = node.lock().map_err(|_| ServiceError::Io {
                detail: "node mutex poisoned".to_string(),
            })?;
            guard.config().socket_path.clone()
        };
        let address = SocketAddr::from_pathname(&socket_path).map_err(|e| ServiceError::Io {
            detail: format!(
                "invalid Unix socket path '{}': {e}. Set --socket to a valid path within the OS address limit",
                socket_path.display()
            ),
        })?;
        if let Some(parent) = socket_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| ServiceError::Io {
                detail: format!("failed to create socket parent dir: {e}"),
            })?;
        }
        if let Ok(meta) = fs::symlink_metadata(&socket_path) {
            let Some(previous_socket) = socket_identity(&meta) else {
                return Err(ServiceError::Io {
                    detail: format!(
                        "refusing to overwrite non-socket path '{}'",
                        socket_path.display()
                    ),
                });
            };
            match UnixStream::connect(&socket_path) {
                Ok(_) => {
                    return Err(ServiceError::SocketInUse {
                        path: socket_path.display().to_string(),
                    });
                }
                Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
                    if socket_at(&socket_path) != Some(previous_socket) {
                        return Err(ServiceError::Io {
                            detail: format!(
                                "socket path '{}' changed during startup; retry the bind",
                                socket_path.display()
                            ),
                        });
                    }
                    fs::remove_file(&socket_path).map_err(|e| ServiceError::Io {
                        detail: format!(
                            "failed to clear stale socket '{}': {e}",
                            socket_path.display()
                        ),
                    })?;
                }
                Err(error) => {
                    return Err(ServiceError::Io {
                        detail: format!(
                            "failed to probe socket '{}': {error}",
                            socket_path.display()
                        ),
                    });
                }
            }
        }
        let listener = UnixListener::bind_addr(&address).map_err(|e| ServiceError::Io {
            detail: format!("failed to bind socket '{}': {e}", socket_path.display()),
        })?;
        let socket_id = socket_at(&socket_path).ok_or_else(|| ServiceError::Io {
            detail: format!("cannot identify bound socket '{}'", socket_path.display()),
        })?;
        Ok(Self {
            socket_path,
            socket_id,
            listener,
            node,
            stop_flag: Arc::new(AtomicBool::new(false)),
        })
    }

    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    #[must_use]
    pub fn node(&self) -> Arc<Mutex<FminedNode>> {
        Arc::clone(&self.node)
    }

    /// Signals the accept loop to stop promptly by setting the stop flag and waking any
    /// blocked `accept()` call with a local self-connect.
    pub fn request_stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&self.socket_path);
    }

    /// Runs the local IPC accept loop until a `{"op":"shutdown"}` request arrives or
    /// [`Self::request_stop`] is called.
    pub fn serve_until_shutdown(&self) -> Result<(), ServiceError> {
        while !self.stop_flag.load(Ordering::SeqCst) {
            match self.listener.accept() {
                Ok((stream, _addr)) => {
                    if self.stop_flag.load(Ordering::SeqCst) {
                        drop(stream);
                        break;
                    }
                    let should_stop = self.handle_connection(stream);
                    if should_stop {
                        self.stop_flag.store(true, Ordering::SeqCst);
                        break;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    return Err(ServiceError::Io {
                        detail: format!("socket accept error: {err}"),
                    });
                }
            }
        }
        if let Ok(mut guard) = self.node.lock() {
            guard.shutdown();
        }
        Ok(())
    }

    fn handle_connection(&self, mut stream: UnixStream) -> bool {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(CLIENT_IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(CLIENT_IO_TIMEOUT));

        let mut raw = Vec::new();
        let read_res = {
            let mut limited = (&stream).take((MAX_IPC_LINE_BYTES + 1) as u64);
            let mut reader = BufReader::new(&mut limited);
            reader.read_until(b'\n', &mut raw)
        };
        let (response, stop) = match read_res {
            Err(err) => (
                error_json(5, "FMINE-REF-506", &format!("socket read failed: {err}")),
                false,
            ),
            Ok(0) => return false,
            Ok(_) if raw.len() > MAX_IPC_LINE_BYTES => (
                error_json(
                    3,
                    "FMINE-REF-208",
                    &format!("IPC request exceeds {MAX_IPC_LINE_BYTES} bytes"),
                ),
                false,
            ),
            Ok(_) => match std::str::from_utf8(&raw) {
                Ok(line) => self.dispatch_line(line.trim()),
                Err(_) => (
                    error_json(3, "FMINE-REF-208", "IPC request is not valid UTF-8"),
                    false,
                ),
            },
        };
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.write_all(b"\n");
        let _ = stream.flush();
        stop
    }

    fn dispatch_line(&self, line: &str) -> (String, bool) {
        let op = match find_top_level_field(line, "op") {
            Ok(Some(JsonFieldVal::Str(op))) => op,
            Ok(_) => {
                return (
                    error_json(
                        3,
                        "FMINE-REF-208",
                        "IPC request must be a JSON object with a string 'op' field",
                    ),
                    false,
                );
            }
            Err(detail) => return (error_json(3, "FMINE-REF-208", &detail), false),
        };

        let Ok(mut node) = self.node.lock() else {
            return (
                error_json(5, "FMINE-REF-506", "fmined node state lock poisoned"),
                false,
            );
        };

        match op.as_str() {
            "ping" => (
                format!(
                    "{{\"ok\":true,\"exit_code\":0,\"node_id\":\"{}\",\"role\":\"{}\",\"mode\":\"{}\"}}",
                    escape_json(node.node_id()),
                    crate::config::role_name(node.role()),
                    node.mode().as_str(),
                ),
                false,
            ),
            "status" => (
                cap_ipc_line(
                    "status",
                    format!(
                        "{{\"ok\":true,\"exit_code\":0,\"status\":{}}}",
                        node.status_json()
                    ),
                ),
                false,
            ),
            "leases" => (
                cap_ipc_line(
                    "leases",
                    format!(
                        "{{\"ok\":true,\"exit_code\":0,\"leases\":{}}}",
                        node.leases_json()
                    ),
                ),
                false,
            ),
            "version_vector" => {
                let contact_ns = HostWallClock.now_ns().unwrap_or(0);
                let vv_json = node.version_vector_json(contact_ns);
                let out = format!("{{\"ok\":true,\"exit_code\":0,\"version_vector\":{vv_json}}}");
                (cap_ipc_line("version_vector", out), false)
            }
            "telemetry_status" => (
                cap_ipc_line(
                    "telemetry_status",
                    format!(
                        "{{\"ok\":true,\"exit_code\":0,\"telemetry\":{}}}",
                        node.telemetry_status_json()
                    ),
                ),
                false,
            ),
            "ingest_telemetry" => (handle_ingest_telemetry(&mut node, line), false),
            "claim_trace_historical" => (handle_claim_trace_historical(&node, line), false),
            "reserve_obligation" => (handle_obligation_op(&mut node, line, true), false),
            "resolve_obligation" => (handle_obligation_op(&mut node, line, false), false),
            "open_durable_obligation" => (handle_durable_obligation_open(&mut node, line), false),
            "resolve_durable_obligation" => (
                handle_durable_obligation_close(&mut node, line, false),
                false,
            ),
            "abort_durable_obligation" => (
                handle_durable_obligation_close(&mut node, line, true),
                false,
            ),
            "obligation_status" => {
                let counts = node.durable_obligations().counts();
                let out = format!(
                    "{{\"ok\":true,\"exit_code\":0,\"segments\":{},\"events\":{},\"open\":{},\"resolved\":{},\"aborted\":{},\"indeterminate\":{},\"head_digest\":\"{}\"}}",
                    node.obligation_segment_count(),
                    node.durable_obligations().journal().len(),
                    counts.open,
                    counts.resolved,
                    counts.aborted,
                    counts.indeterminate,
                    node.obligation_head_digest().to_hex(),
                );
                (cap_ipc_line("obligation_status", out), false)
            }
            "commit" => {
                let Some(cell_id) = extract_json_string(line, "cell_id") else {
                    return (
                        error_json(3, "FMINE-REF-208", "commit request missing 'cell_id'"),
                        false,
                    );
                };
                let Some(key) = extract_json_string(line, "key") else {
                    return (
                        error_json(3, "FMINE-REF-208", "commit request missing 'key'"),
                        false,
                    );
                };
                let Some(value) = extract_json_string(line, "value") else {
                    return (
                        error_json(3, "FMINE-REF-208", "commit request missing 'value'"),
                        false,
                    );
                };
                match node.commit_put(&cell_id, &key, value.into_bytes(), current_unix_ns()) {
                    Ok(receipt) => (
                        cap_ipc_line(
                            "commit",
                            format!(
                                "{{\"ok\":true,\"exit_code\":0,\"cell_id\":\"{}\",\"epoch\":{},\"seq\":{},\"batch_digest\":\"{}\",\"mmr_root\":\"{}\"}}",
                                escape_json(&receipt.cell_id),
                                receipt.epoch,
                                receipt.seq,
                                receipt.batch_digest,
                                receipt.mmr_root,
                            ),
                        ),
                        false,
                    ),
                    Err(err) => {
                        let refusal = err.to_refusal();
                        (
                            error_json(err.exit_code(), refusal.code, &err.to_string()),
                            false,
                        )
                    }
                }
            }
            "shutdown" => {
                node.shutdown();
                (
                    "{\"ok\":true,\"exit_code\":0,\"status\":\"shutting_down\"}".to_string(),
                    true,
                )
            }
            other => (
                error_json(
                    3,
                    "FMINE-REF-208",
                    &format!("unknown fmined IPC op '{other}'"),
                ),
                false,
            ),
        }
    }
}

impl Drop for FminedServer {
    fn drop(&mut self) {
        if socket_at(&self.socket_path) == Some(self.socket_id) {
            let _ = fs::remove_file(&self.socket_path);
        }
    }
}

/// Thin local Unix socket client for talking to `<node>/fmined.sock`.
pub struct FminedClient;

impl FminedClient {
    /// Sends one NDJSON request line to `socket_path` and returns the trimmed response line.
    pub fn send_request(socket_path: &Path, request_json: &str) -> Result<String, ServiceError> {
        if request_json.len() > MAX_IPC_LINE_BYTES || request_json.contains('\n') {
            return Err(ServiceError::Protocol {
                detail: "request must be a single line within MAX_IPC_LINE_BYTES".to_string(),
            });
        }
        let mut stream = UnixStream::connect(socket_path).map_err(|e| ServiceError::Io {
            detail: format!("failed to connect to '{}': {e}", socket_path.display()),
        })?;
        let _ = stream.set_read_timeout(Some(CLIENT_IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(CLIENT_IO_TIMEOUT));
        stream
            .write_all(request_json.as_bytes())
            .and_then(|()| stream.write_all(b"\n"))
            .and_then(|()| stream.flush())
            .map_err(|e| ServiceError::Io {
                detail: format!("failed to write IPC request: {e}"),
            })?;

        let mut buf = Vec::new();
        let mut limited = (&stream).take((MAX_IPC_LINE_BYTES + 1) as u64);
        let mut reader = BufReader::new(&mut limited);
        reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| ServiceError::Io {
                detail: format!("failed to read IPC response: {e}"),
            })?;
        if buf.len() > MAX_IPC_LINE_BYTES {
            return Err(ServiceError::Protocol {
                detail: "IPC response exceeded MAX_IPC_LINE_BYTES".to_string(),
            });
        }
        let text = String::from_utf8(buf).map_err(|_| ServiceError::Protocol {
            detail: "IPC response is not valid UTF-8".to_string(),
        })?;
        Ok(text.trim_end_matches(&['\r', '\n'][..]).to_string())
    }
}

fn cap_ipc_line(op: &str, out: String) -> String {
    // Account for the trailing '\n' written by FminedServer so FminedClient::send_request
    // never rejects a server-capped line as exceeding MAX_IPC_LINE_BYTES.
    if out.len().saturating_add(1) > MAX_IPC_LINE_BYTES {
        error_json(
            3,
            "FMINE-REF-207",
            &format!("{op} response exceeds {MAX_IPC_LINE_BYTES} byte IPC cap"),
        )
    } else {
        out
    }
}

fn error_json(exit_code: u8, code: &str, detail: &str) -> String {
    format!(
        "{{\"ok\":false,\"exit_code\":{exit_code},\"code\":\"{}\",\"error\":\"{}\"}}",
        escape_json(code),
        escape_json(detail)
    )
}

fn handle_claim_trace_historical(node: &FminedNode, line: &str) -> String {
    handle_claim_trace_historical_with_clock(node, line, &HostWallClock)
}

fn handle_claim_trace_historical_with_clock(
    node: &FminedNode,
    line: &str,
    clock: &impl WallClock,
) -> String {
    let Some(cell_id) = extract_json_string(line, "cell_id") else {
        return error_json(
            3,
            "FMINE-REF-109",
            "claim_trace_historical missing string 'cell_id'",
        );
    };
    let Some(root_id) = extract_json_string(line, "root_id") else {
        return error_json(
            3,
            "FMINE-REF-109",
            "claim_trace_historical missing string 'root_id'",
        );
    };
    let Some(as_of_seq) = extract_json_u64(line, "as_of_seq") else {
        return error_json(
            3,
            "FMINE-REF-109",
            "claim_trace_historical missing unsigned integer 'as_of_seq'",
        );
    };
    let Some(anchor_applied) = extract_json_u64(line, "anchor_applied") else {
        return error_json(
            3,
            "FMINE-REF-109",
            "claim_trace_historical missing unsigned integer 'anchor_applied'",
        );
    };
    let Some(anchor_head_hex) = extract_json_string(line, "anchor_head") else {
        return error_json(
            3,
            "FMINE-REF-109",
            "claim_trace_historical missing string 'anchor_head'",
        );
    };
    let anchor_head = match parse_digest32_hex(&anchor_head_hex) {
        Ok(d) => d,
        Err(r) => return error_json(r.exit_code, r.code, &r.what),
    };

    let token_bytes = match extract_optional_json_string(line, "clearance_token_hex") {
        Ok(None) => None,
        Ok(Some(hex)) => match decode_hex_bytes(&hex) {
            Ok(bytes) => Some(bytes),
            Err(detail) => return error_json(3, "FMINE-REF-109", &detail),
        },
        Err(detail) => return error_json(3, "FMINE-REF-109", &detail),
    };
    let caller_now_ns = match extract_optional_json_i64(line, "now_ns") {
        Ok(v) => v,
        Err(detail) => return error_json(3, "FMINE-REF-109", &detail),
    };
    // DESIGN (bd-sa9g): retain the token/now_ns wire pair for client compatibility, but the
    // caller's timestamp is never the authorization clock. Live socket clearance validates
    // against the daemon's wall clock so replaying an earlier now_ns cannot revive an expired
    // or not-yet-valid token.
    let now_ns = match (token_bytes.as_ref(), caller_now_ns) {
        (None, None) => None,
        (Some(_), Some(_)) => match clock.now_ns() {
            Ok(now) => Some(now),
            Err(error) => {
                return error_json(
                    5,
                    "FMINE-REF-506",
                    &format!("cannot check clearance token against server wall clock: {error}"),
                );
            }
        },
        _ => {
            return error_json(
                3,
                "FMINE-REF-109",
                "clearance_token and now_ns must be provided together",
            );
        }
    };

    let query = HistoricalTraceQuery {
        cell_id,
        root_id,
        as_of_seq,
        anchor_applied,
        anchor_head,
    };

    match node.query_historical_lineage(&query, token_bytes.as_deref(), now_ns) {
        Ok(resp) => {
            let out = format!(
                "{{\"ok\":true,\"exit_code\":0,\"payload\":{}}}",
                resp.to_json()
            );
            cap_ipc_line("historical lineage", out)
        }
        Err(refusal) => error_json(refusal.exit_code, refusal.code, &refusal.what),
    }
}

fn handle_obligation_op(node: &mut FminedNode, line: &str, reserve: bool) -> String {
    let op = if reserve {
        "reserve_obligation"
    } else {
        "resolve_obligation"
    };
    let Some(cell_id) = extract_json_string(line, "cell_id") else {
        return error_json(3, "FMINE-REF-208", &format!("{op} missing 'cell_id'"));
    };
    let Some(obligation_id) = extract_json_string(line, "obligation_id") else {
        return error_json(3, "FMINE-REF-208", &format!("{op} missing 'obligation_id'"));
    };
    let payload = match extract_optional_json_string(line, "payload") {
        Ok(v) => v.unwrap_or_default(),
        Err(detail) => return error_json(3, "FMINE-REF-208", &detail),
    };
    let res = if reserve {
        node.commit_reserve_obligation(
            &cell_id,
            &obligation_id,
            payload.into_bytes(),
            current_unix_ns(),
        )
    } else {
        node.commit_resolve_obligation(
            &cell_id,
            &obligation_id,
            payload.into_bytes(),
            current_unix_ns(),
        )
    };
    match res {
        Ok(receipt) => cap_ipc_line(
            op,
            format!(
                "{{\"ok\":true,\"exit_code\":0,\"cell_id\":\"{}\",\"obligation_id\":\"{}\",\"epoch\":{},\"seq\":{},\"batch_digest\":\"{}\",\"mmr_root\":\"{}\"}}",
                escape_json(&receipt.cell_id),
                escape_json(&obligation_id),
                receipt.epoch,
                receipt.seq,
                receipt.batch_digest,
                receipt.mmr_root,
            ),
        ),
        Err(err) => {
            let refusal = err.to_refusal();
            error_json(err.exit_code(), refusal.code, &err.to_string())
        }
    }
}

fn handle_durable_obligation_open(node: &mut FminedNode, line: &str) -> String {
    let Some(obligation_id) = extract_json_string(line, "obligation_id") else {
        return error_json(
            3,
            "FMINE-REF-208",
            "open_durable_obligation missing 'obligation_id'",
        );
    };
    let Some(kind_code) = extract_json_string(line, "kind") else {
        return error_json(3, "FMINE-REF-208", "open_durable_obligation missing 'kind'");
    };
    let Some(kind) = ObligationKind::from_code(&kind_code) else {
        return error_json(
            3,
            "FMINE-REF-107",
            &format!("unknown obligation kind '{kind_code}'"),
        );
    };
    let owner_region = match kind {
        ObligationKind::ObSyncAck => RegionKind::PeerSession,
        ObligationKind::ObSeal | ObligationKind::ObLab => RegionKind::ObjectStore,
        ObligationKind::ObPost => RegionKind::FinanceBridge,
        ObligationKind::ObReview | ObligationKind::ObEffect | ObligationKind::ObCommit => {
            RegionKind::Effect
        }
        ObligationKind::ObTarp => RegionKind::Operations,
    };
    let at_ns = match extract_optional_json_i64(line, "at_ns") {
        Ok(Some(ts)) => ts,
        Ok(None) => HostWallClock.now_ns().unwrap_or(0),
        Err(detail) => return error_json(3, "FMINE-REF-208", &detail),
    };
    match node.open_durable_obligation(&obligation_id, kind, owner_region, at_ns) {
        Ok(()) => cap_ipc_line(
            "open_durable_obligation",
            format!(
                "{{\"ok\":true,\"exit_code\":0,\"obligation_id\":\"{}\",\"kind\":\"{}\",\"segments\":{},\"events\":{},\"head_digest\":\"{}\"}}",
                escape_json(&obligation_id),
                kind.code(),
                node.obligation_segment_count(),
                node.durable_obligations().journal().len(),
                node.obligation_head_digest().to_hex(),
            ),
        ),
        Err(err) => {
            let refusal = err.to_refusal();
            error_json(err.exit_code(), refusal.code, &err.to_string())
        }
    }
}

fn handle_durable_obligation_close(node: &mut FminedNode, line: &str, abort: bool) -> String {
    let op = if abort {
        "abort_durable_obligation"
    } else {
        "resolve_durable_obligation"
    };
    let Some(obligation_id) = extract_json_string(line, "obligation_id") else {
        return error_json(3, "FMINE-REF-208", &format!("{op} missing 'obligation_id'"));
    };
    let note = match extract_optional_json_string(line, if abort { "reason" } else { "note" }) {
        Ok(v) => v.unwrap_or_default(),
        Err(detail) => return error_json(3, "FMINE-REF-208", &detail),
    };
    let at_ns = match extract_optional_json_i64(line, "at_ns") {
        Ok(Some(ts)) => ts,
        Ok(None) => HostWallClock.now_ns().unwrap_or(0),
        Err(detail) => return error_json(3, "FMINE-REF-208", &detail),
    };
    let res = if abort {
        node.abort_durable_obligation(&obligation_id, at_ns, &note)
    } else {
        node.resolve_durable_obligation(&obligation_id, at_ns, &note)
    };
    match res {
        Ok(()) => cap_ipc_line(
            op,
            format!(
                "{{\"ok\":true,\"exit_code\":0,\"obligation_id\":\"{}\",\"segments\":{},\"events\":{},\"head_digest\":\"{}\"}}",
                escape_json(&obligation_id),
                node.obligation_segment_count(),
                node.durable_obligations().journal().len(),
                node.obligation_head_digest().to_hex(),
            ),
        ),
        Err(err) => {
            let refusal = err.to_refusal();
            error_json(err.exit_code(), refusal.code, &err.to_string())
        }
    }
}

fn handle_ingest_telemetry(node: &mut FminedNode, line: &str) -> String {
    let raw_samples = match find_top_level_field(line, "samples") {
        Ok(Some(JsonFieldVal::Raw(raw))) => raw,
        Ok(Some(JsonFieldVal::Str(_))) | Ok(None) => {
            return error_json(
                3,
                "FMINE-REF-208",
                "ingest_telemetry request missing JSON array 'samples'",
            );
        }
        Err(detail) => return error_json(3, "FMINE-REF-208", &detail),
    };
    let samples = match parse_telemetry_samples_json(&raw_samples) {
        Ok(s) => s,
        Err(detail) => return error_json(3, "FMINE-REF-109", &detail),
    };
    match node.ingest_telemetry_batch(&samples) {
        Ok(outcome) => {
            let receipt_json = match outcome.continuity_receipt {
                None => "null".to_string(),
                Some(r) => {
                    let reason = match r.drop_reason {
                        DropReason::QueueOverloadDownsampled => "overload_downsampled",
                        DropReason::QueueHardLimitRejected => "hard_limit_rejected",
                    };
                    format!(
                        "{{\"receipt_seq\":{},\"drop_reason\":\"{reason}\",\"window_start_ns\":{},\"window_end_ns\":{},\"total_offered\":{},\"admitted_count\":{},\"dropped_count\":{},\"ring_retained_count\":{},\"receipt_digest\":\"{}\"}}",
                        r.receipt_seq,
                        r.window_start_ns,
                        r.window_end_ns,
                        r.total_offered,
                        r.admitted_count,
                        r.dropped_count,
                        r.ring_retained_count,
                        r.receipt_digest,
                    )
                }
            };
            cap_ipc_line(
                "ingest_telemetry",
                format!(
                    "{{\"ok\":true,\"exit_code\":0,\"admitted_count\":{},\"dropped_count\":{},\"sealed_segments_count\":{},\"continuity_receipt\":{receipt_json}}}",
                    outcome.admitted_count,
                    outcome.dropped_count,
                    outcome.sealed_segments.len(),
                ),
            )
        }
        Err(err) => {
            let refusal = err.to_refusal();
            error_json(err.exit_code(), refusal.code, &err.to_string())
        }
    }
}

fn parse_telemetry_samples_json(raw: &str) -> Result<Vec<TelemetrySample>, String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('[') || !trimmed.ends_with(']') {
        return Err("field 'samples' must be a JSON array".to_string());
    }
    let inner = trimmed[1..trimmed.len() - 1].trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    let mut samples = Vec::new();
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'{' {
            return Err("every element of 'samples' must be a JSON object".to_string());
        }
        let start = i;
        let mut depth = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'"' => {
                    let (_, after) = parse_json_string_at(inner, i)
                        .ok_or_else(|| "malformed string in telemetry sample".to_string())?;
                    i = after;
                    continue;
                }
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    if depth == 0 {
                        return Err("unexpected closing delimiter in 'samples'".to_string());
                    }
                    depth -= 1;
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
        if depth != 0 {
            return Err("unterminated object in 'samples'".to_string());
        }
        samples.push(parse_telemetry_sample_obj(&inner[start..i])?);
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() {
            if bytes[i] != b',' {
                return Err("expected ',' between elements of 'samples'".to_string());
            }
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                return Err("trailing comma in 'samples' array".to_string());
            }
        }
    }
    Ok(samples)
}

fn parse_telemetry_sample_obj(obj: &str) -> Result<TelemetrySample, String> {
    let bytes = obj.as_bytes();
    if !obj.starts_with('{') || !obj.ends_with('}') {
        return Err("telemetry sample must be a JSON object".to_string());
    }
    let mut i = 1usize;
    let end = bytes.len() - 1;
    let mut seen = BTreeSet::new();
    let mut signal_id: Option<u32> = None;
    let mut timestamp_ns: Option<u64> = None;
    let mut value_scaled: Option<i64> = None;
    let mut scale_exp10: Option<i8> = None;
    let mut quality_flags: Option<u16> = None;

    while i < end {
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end {
            break;
        }
        let (name, next_i) = parse_json_string_at(obj, i)
            .ok_or_else(|| "malformed field name in telemetry sample".to_string())?;
        if !seen.insert(name.clone()) {
            return Err(format!("duplicate field '{name}' in telemetry sample"));
        }
        i = next_i;
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end || bytes[i] != b':' {
            return Err("missing ':' in telemetry sample".to_string());
        }
        i += 1;
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val_start = i;
        while i < end && bytes[i] != b',' {
            if bytes[i] == b'"' || bytes[i] == b'{' || bytes[i] == b'[' {
                return Err(format!(
                    "telemetry sample field '{name}' must be an integer"
                ));
            }
            i += 1;
        }
        let raw_val = obj[val_start..i].trim();
        if raw_val.is_empty() {
            return Err(format!("telemetry sample field '{name}' missing value"));
        }
        if raw_val.starts_with('+') {
            return Err(format!(
                "telemetry sample field '{name}' must not have leading '+'"
            ));
        }
        match name.as_str() {
            "signal_id" => {
                signal_id = Some(
                    raw_val
                        .parse::<u32>()
                        .map_err(|_| "telemetry sample 'signal_id' must be u32".to_string())?,
                );
            }
            "timestamp_ns" => {
                timestamp_ns = Some(
                    raw_val
                        .parse::<u64>()
                        .map_err(|_| "telemetry sample 'timestamp_ns' must be u64".to_string())?,
                );
            }
            "value_scaled" => {
                value_scaled = Some(
                    raw_val
                        .parse::<i64>()
                        .map_err(|_| "telemetry sample 'value_scaled' must be i64".to_string())?,
                );
            }
            "scale_exp10" => {
                scale_exp10 = Some(
                    raw_val
                        .parse::<i8>()
                        .map_err(|_| "telemetry sample 'scale_exp10' must be i8".to_string())?,
                );
            }
            "quality_flags" => {
                if raw_val == "null" {
                    quality_flags = Some(0);
                } else {
                    quality_flags =
                        Some(raw_val.parse::<u16>().map_err(|_| {
                            "telemetry sample 'quality_flags' must be u16".to_string()
                        })?);
                }
            }
            other => {
                return Err(format!("unknown telemetry sample field '{other}'"));
            }
        }
        if i < end {
            i += 1; // consume ','
            while i < end && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= end {
                return Err("trailing comma in telemetry sample".to_string());
            }
        }
    }

    Ok(TelemetrySample {
        signal_id: signal_id.ok_or_else(|| "telemetry sample missing 'signal_id'".to_string())?,
        timestamp_ns: timestamp_ns
            .ok_or_else(|| "telemetry sample missing 'timestamp_ns'".to_string())?,
        value_scaled: value_scaled
            .ok_or_else(|| "telemetry sample missing 'value_scaled'".to_string())?,
        scale_exp10: scale_exp10
            .ok_or_else(|| "telemetry sample missing 'scale_exp10'".to_string())?,
        quality_flags: quality_flags.unwrap_or(0),
    })
}

fn decode_hex_bytes(hex: &str) -> Result<Vec<u8>, String> {
    let trimmed = hex.trim();
    if trimmed.is_empty() || !trimmed.len().is_multiple_of(2) {
        return Err("clearance_token_hex must be non-empty even-length hex".to_string());
    }
    let bytes = trimmed.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err("clearance_token_hex contains non-hexadecimal byte".to_string()),
    }
}

enum JsonFieldVal {
    Str(String),
    Raw(String),
}

fn find_top_level_field(json: &str, key: &str) -> Result<Option<JsonFieldVal>, String> {
    let trimmed = json.trim();
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return Err("IPC request is not a JSON object".to_string());
    }
    let bytes = trimmed.as_bytes();
    let mut i = 1usize;
    let end = bytes.len() - 1;
    let mut seen = BTreeSet::new();
    let mut found: Option<JsonFieldVal> = None;
    while i < end {
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end {
            break;
        }
        let (field_name, next_i) = parse_json_string_at(trimmed, i)
            .ok_or_else(|| "malformed JSON field name".to_string())?;
        if !seen.insert(field_name.clone()) {
            return Err(format!("duplicate JSON field '{field_name}'"));
        }
        i = next_i;
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end || bytes[i] != b':' {
            return Err("malformed JSON object missing ':'".to_string());
        }
        i += 1;
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end {
            return Err("malformed JSON object missing field value".to_string());
        }
        let value = if bytes[i] == b'"' {
            let (val, after_val) = parse_json_string_at(trimmed, i)
                .ok_or_else(|| "malformed JSON string value".to_string())?;
            i = after_val;
            JsonFieldVal::Str(val)
        } else {
            let start = i;
            let mut depth = 0usize;
            while i < end {
                match bytes[i] {
                    b'"' => {
                        let (_, after) = parse_json_string_at(trimmed, i)
                            .ok_or_else(|| "malformed JSON nested string".to_string())?;
                        i = after;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        if depth == 0 {
                            break;
                        }
                        depth -= 1;
                    }
                    b',' if depth == 0 => break,
                    _ => {}
                }
                i += 1;
            }
            if depth != 0 {
                return Err("unterminated nested JSON value".to_string());
            }
            let raw = trimmed[start..i].trim().to_string();
            if raw.is_empty() {
                return Err("malformed JSON object missing field value".to_string());
            }
            JsonFieldVal::Raw(raw)
        };
        if field_name == key {
            found = Some(value);
        }
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < end {
            if bytes[i] != b',' {
                return Err("malformed JSON object missing ',' between fields".to_string());
            }
            i += 1;
            while i < end && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= end {
                return Err("malformed JSON object trailing ','".to_string());
            }
        }
    }
    Ok(found)
}

fn extract_json_u64(json: &str, key: &str) -> Option<u64> {
    match find_top_level_field(json, key).ok()?? {
        JsonFieldVal::Raw(raw) => raw.parse::<u64>().ok(),
        JsonFieldVal::Str(_) => None,
    }
}

fn extract_optional_json_string(json: &str, key: &str) -> Result<Option<String>, String> {
    match find_top_level_field(json, key)? {
        None => Ok(None),
        Some(JsonFieldVal::Str(s)) => Ok(Some(s)),
        Some(JsonFieldVal::Raw(raw)) if raw == "null" => Ok(None),
        Some(JsonFieldVal::Raw(_)) => Err(format!("field '{key}' must be a JSON string")),
    }
}

fn extract_optional_json_i64(json: &str, key: &str) -> Result<Option<i64>, String> {
    match find_top_level_field(json, key)? {
        None => Ok(None),
        Some(JsonFieldVal::Raw(raw)) if raw == "null" => Ok(None),
        Some(JsonFieldVal::Raw(raw)) => raw
            .parse::<i64>()
            .map(Some)
            .map_err(|_| format!("field '{key}' must be a signed 64-bit integer")),
        Some(JsonFieldVal::Str(_)) => Err(format!("field '{key}' must be a signed 64-bit integer")),
    }
}

fn current_unix_ns() -> u64 {
    HostWallClock
        .now_ns()
        .ok()
        .and_then(|ns| u64::try_from(ns).ok())
        .unwrap_or(0)
}

/// Extracts a top-level JSON string value for `"key"` from a JSON object, rejecting duplicate
/// fields and malformed object structure via [`find_top_level_field`].
fn extract_json_string(json: &str, key: &str) -> Option<String> {
    match find_top_level_field(json, key).ok()?? {
        JsonFieldVal::Str(val) => Some(val),
        JsonFieldVal::Raw(_) => None,
    }
}

fn parse_json_string_at(s: &str, start: usize) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = s[start + 1..].char_indices();
    while let Some((rel, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, start + 1 + rel + 1)),
            '\\' => {
                let (_, esc) = chars.next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    _ => return None,
                }
            }
            c if (c as u32) < 0x20 => return None,
            c => out.push(c),
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use fmine_authz::macaroon::{
        Caveat, FmKeyRing, KeyId, PrincipalKind, SecretKey, encode_macaroon,
    };
    use fmine_claim::{Confidentiality, LabelRegistry};
    use fmine_projection::lineage::{
        LineageNodeKind, LineageNodeSpec, LineageStatus, encode_node, node_key,
    };
    use fmine_runtime::{ClockError, region::Role};

    use crate::config::NodeConfig;

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct FixedClock(Result<i64, ClockError>);

    impl WallClock for FixedClock {
        fn now_ns(&self) -> Result<i64, ClockError> {
            self.0
        }
    }

    fn lineage(walled: bool) -> (TempDirGuard, FminedNode, HistoricalTraceQuery, Vec<u8>) {
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "fmine_socket_time_auth_{}_{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let guard = TempDirGuard(dir.clone());
        let cell = "CELL-TIME-AUTH";
        let mut config = NodeConfig::new("time-auth-test", Role::Site, &dir).unwrap();
        config.cells.push(cell.into());
        let mut node = FminedNode::boot(config, 0).unwrap();
        let labels = LabelRegistry::new(["time-test-venture"], ["W-TIME"]).unwrap();
        let wall = labels.wall("W-TIME").unwrap();
        let ring = FmKeyRing::new(
            KeyId::new("active").unwrap(),
            SecretKey::from_bytes([1; 32], "active").unwrap(),
            KeyId::new("retired").unwrap(),
            SecretKey::from_bytes([2; 32], "retired").unwrap(),
        )
        .unwrap();
        let token = ring
            .mint(
                "time-auth-token",
                "fmined-test",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Service,
                        id: "time-test-reader".into(),
                    },
                    Caveat::Scope("internal_read".into()),
                    Caveat::MnpiWall("W-TIME".into()),
                    Caveat::IssuedAtNs(100),
                    Caveat::ExpiresAtNs(200),
                ],
            )
            .unwrap();
        node.set_authz_keyring(ring, labels);
        node.admit_lineage_cell(
            cell,
            if walled {
                Confidentiality::mnpi(wall)
            } else {
                Confidentiality::public()
            },
        );
        let spec = LineageNodeSpec {
            node_id: "claim-time-test".into(),
            kind: LineageNodeKind::Claim,
            available_at_ns: 0,
            status: LineageStatus::Active,
            parents: Vec::new(),
        };
        let receipt = node
            .commit_put(cell, &node_key(&spec.node_id), encode_node(&spec), 0)
            .unwrap();
        node.attach_lineage_projection_at(dir.join("lineage.db"))
            .unwrap();
        node.catch_up_lineage_cell(cell).unwrap();
        let query = HistoricalTraceQuery {
            cell_id: cell.into(),
            root_id: spec.node_id,
            as_of_seq: 0,
            anchor_applied: 1,
            anchor_head: receipt.batch_digest,
        };
        (guard, node, query, encode_macaroon(&token).unwrap())
    }

    fn request(query: &HistoricalTraceQuery, token: Option<&[u8]>, caller_now: i64) -> String {
        let credential = token.map_or_else(String::new, |bytes| {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            format!(",\"clearance_token_hex\":\"{hex}\",\"now_ns\":{caller_now}")
        });
        format!(
            "{{\"op\":\"claim_trace_historical\",\"cell_id\":\"{}\",\"root_id\":\"{}\",\"as_of_seq\":0,\"anchor_applied\":1,\"anchor_head\":\"{}\"{credential}}}",
            query.cell_id, query.root_id, query.anchor_head
        )
    }

    #[test]
    fn historical_socket_uses_server_time_for_clearance_windows() {
        let (_guard, node, query, token) = lineage(true);
        let before = node.ledger().as_of_seq(&query.cell_id, 1).unwrap();
        let expected = node
            .query_historical_lineage(&query, Some(&token), Some(150))
            .unwrap()
            .to_json();
        let wire = request(&query, Some(&token), 150);

        for (server_now, reason) in [(99, "not yet valid"), (201, "expired")] {
            let denied =
                handle_claim_trace_historical_with_clock(&node, &wire, &FixedClock(Ok(server_now)));
            assert!(denied.contains("FMINE-REF-304"), "{denied}");
            assert!(denied.contains(reason), "{denied}");
            assert!(!denied.contains(&query.root_id), "{denied}");
            assert!(!denied.contains("\"payload\""), "{denied}");
        }

        for server_now in [100, 150, 200] {
            for caller_now in [0, 150, i64::MAX] {
                let actual = handle_claim_trace_historical_with_clock(
                    &node,
                    &request(&query, Some(&token), caller_now),
                    &FixedClock(Ok(server_now)),
                );
                assert_eq!(
                    actual,
                    format!("{{\"ok\":true,\"exit_code\":0,\"payload\":{expected}}}")
                );
            }
        }
        assert_eq!(node.ledger().as_of_seq(&query.cell_id, 1).unwrap(), before);
    }

    #[test]
    fn historical_socket_clock_failure_refuses_tokens_but_public_reads_need_no_clock() {
        let (_guard, node, query, token) = lineage(false);
        for error in [ClockError::BeforeUnixEpoch, ClockError::NanosecondOverflow] {
            let clock = FixedClock(Err(error));
            let denied = handle_claim_trace_historical_with_clock(
                &node,
                &request(&query, Some(&token), 150),
                &clock,
            );
            assert!(denied.contains("FMINE-REF-506"), "{denied}");
            assert!(denied.contains("server wall clock"), "{denied}");
            assert!(!denied.contains("\"payload\""), "{denied}");

            let public =
                handle_claim_trace_historical_with_clock(&node, &request(&query, None, 0), &clock);
            assert!(public.contains("\"ok\":true"), "{public}");
            assert!(public.contains(&query.root_id), "{public}");
        }
    }
}
