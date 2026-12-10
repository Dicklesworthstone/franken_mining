//! Determinism: BitwisePortable
//!
//! Configuration and CLI argument parsing for `fmined` (`BD-119`, plan §26.6, §30.3).

use std::collections::BTreeSet;
use std::path::PathBuf;

use fmine_runtime::obligations::{
    DEFAULT_MAX_OBLIGATION_SEGMENT_BYTES, MIN_OBLIGATION_SEGMENT_BYTES,
};
use fmine_runtime::region::Role;
use fmine_telemetry::backpressure::IngestPolicy;
use fmine_telemetry::segment::{DEFAULT_MAX_SEGMENT_BYTES, DEFAULT_SEAL_INTERVAL_NS};

use crate::ServiceError;

/// CLI usage summary for `fmined`.
pub const USAGE: &str = "fmined --role <site|regional|enterprise|relay> --node-id <id> --data-dir <dir> [--socket <path>] [--cell <cell_id>]... [--peer <peer_id>]... [--clearance <path>] [--obligation-max-segment-bytes <bytes>] [--telemetry-site <site_id> [--telemetry-max-batch <n>] [--telemetry-ring-capacity <n>] [--telemetry-stride <n>]] [--in-memory] [--once-status] | fmined --ipc-send <socket>";

/// Default per-batch telemetry admission bound when `--telemetry-site` is enabled without overrides.
pub const DEFAULT_TELEMETRY_MAX_BATCH: usize = 1_000;
/// Default raw ring-buffer retention capacity when `--telemetry-site` is enabled without overrides.
pub const DEFAULT_TELEMETRY_RING_CAPACITY: usize = 4_096;
/// Default deterministic overload downsampling stride (`>= 2`).
pub const DEFAULT_TELEMETRY_STRIDE: usize = 2;
/// Default segment sample cap for CLI-configured site telemetry ingest.
pub const DEFAULT_TELEMETRY_MAX_SEGMENT_SAMPLES: usize = 10_000;

/// Validated node daemon configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeConfig {
    pub node_id: String,
    pub role: Role,
    pub data_dir: PathBuf,
    pub socket_path: PathBuf,
    /// Initial local authority cells leased by this node.
    pub cells: Vec<String>,
    /// Initial sync peers managed under `SyncRegion`.
    pub peers: Vec<String>,
    /// When `true`, persist committed batches to `FMT-SEG-1` segments and stage CAS under `data_dir`.
    pub persist_segments: bool,
    /// Optional site telemetry ingest policy (`Role::Site` only, §26.6–§26.8, `PO-BED-7`).
    pub telemetry_policy: Option<IngestPolicy>,
    /// Optional `fmine doctor --emit-clearance` file verified at boot before clearing
    /// `ReadOnlyAuditRequired` (`NB-20.1`).
    pub clearance_path: Option<PathBuf>,
    /// Rotation size threshold for `<data_dir>/obligations/ob_NNNNNN.seg` (default 16 MiB).
    pub obligation_max_segment_bytes: u64,
}

impl NodeConfig {
    /// Builds a validated [`NodeConfig`] with default socket path `<data_dir>/fmined.sock`.
    pub fn new(
        node_id: impl Into<String>,
        role: Role,
        data_dir: impl Into<PathBuf>,
    ) -> Result<Self, ServiceError> {
        let data_dir = data_dir.into();
        let socket_path = data_dir.join("fmined.sock");
        let cfg = Self {
            node_id: node_id.into(),
            role,
            data_dir,
            socket_path,
            cells: Vec::new(),
            peers: Vec::new(),
            persist_segments: false,
            telemetry_policy: None,
            clearance_path: None,
            obligation_max_segment_bytes: DEFAULT_MAX_OBLIGATION_SEGMENT_BYTES,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validates node identifier, socket path, and deduplicated cell/peer names.
    pub fn validate(&self) -> Result<(), ServiceError> {
        let id = self.node_id.trim();
        if id.is_empty() || id != self.node_id || id.len() > 128 {
            return Err(ServiceError::InvalidConfig {
                detail: "node_id must be 1..=128 non-padded characters".to_string(),
            });
        }
        if self.data_dir.as_os_str().is_empty() {
            return Err(ServiceError::InvalidConfig {
                detail: "data_dir must not be empty".to_string(),
            });
        }
        if self.socket_path.as_os_str().is_empty() {
            return Err(ServiceError::InvalidConfig {
                detail: "socket_path must not be empty".to_string(),
            });
        }
        let mut seen_cells = BTreeSet::new();
        for cell in &self.cells {
            if cell.trim().is_empty() || cell.trim() != cell {
                return Err(ServiceError::InvalidConfig {
                    detail: format!("invalid cell_id '{cell}'"),
                });
            }
            if !seen_cells.insert(cell.as_str()) {
                return Err(ServiceError::InvalidConfig {
                    detail: format!("duplicate cell_id '{cell}'"),
                });
            }
        }
        let mut seen_peers = BTreeSet::new();
        for peer in &self.peers {
            if peer.trim().is_empty() || peer.trim() != peer {
                return Err(ServiceError::InvalidConfig {
                    detail: format!("invalid peer_id '{peer}'"),
                });
            }
            if !seen_peers.insert(peer.as_str()) {
                return Err(ServiceError::InvalidConfig {
                    detail: format!("duplicate peer_id '{peer}'"),
                });
            }
        }
        if let Some(ref policy) = self.telemetry_policy {
            if self.role != Role::Site {
                return Err(ServiceError::InvalidConfig {
                    detail: format!(
                        "telemetry ingest requires role 'site' (got '{}', §26.6 role isolation)",
                        role_name(self.role)
                    ),
                });
            }
            policy.validate()?;
        }
        if self.obligation_max_segment_bytes < MIN_OBLIGATION_SEGMENT_BYTES {
            return Err(ServiceError::InvalidConfig {
                detail: format!(
                    "obligation_max_segment_bytes {} must be >= {MIN_OBLIGATION_SEGMENT_BYTES}",
                    self.obligation_max_segment_bytes
                ),
            });
        }
        Ok(())
    }
}

/// Parses one of the four plan §26.6 node roles.
pub fn parse_role(raw: &str) -> Result<Role, ServiceError> {
    match raw.trim() {
        "site" => Ok(Role::Site),
        "regional" => Ok(Role::Regional),
        "enterprise" => Ok(Role::Enterprise),
        "relay" => Ok(Role::Relay),
        other => Err(ServiceError::InvalidConfig {
            detail: format!("unknown role '{other}' (expected site|regional|enterprise|relay)"),
        }),
    }
}

/// Stable lowercase spelling of [`Role`].
#[must_use]
pub const fn role_name(role: Role) -> &'static str {
    match role {
        Role::Site => "site",
        Role::Regional => "regional",
        Role::Enterprise => "enterprise",
        Role::Relay => "relay",
    }
}

/// Parsed CLI invocation for `fmined`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliArgs {
    pub config: NodeConfig,
    /// If `true`, boot, print deterministic status JSON, and exit `0` without binding the socket.
    pub once_status: bool,
    /// If `true`, print usage and exit `0`.
    pub help: bool,
    /// If `Some(path)`, send one bounded NDJSON line from stdin to `<path>` and print the reply.
    pub ipc_send_socket: Option<PathBuf>,
}

/// Parses `fmined` command-line arguments (excluding argv\[0\]).
pub fn parse_cli_args(args: &[String]) -> Result<CliArgs, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        let placeholder = NodeConfig {
            node_id: "help".to_string(),
            role: Role::Site,
            data_dir: PathBuf::from("."),
            socket_path: PathBuf::from("./fmined.sock"),
            cells: Vec::new(),
            peers: Vec::new(),
            persist_segments: false,
            telemetry_policy: None,
            clearance_path: None,
            obligation_max_segment_bytes: DEFAULT_MAX_OBLIGATION_SEGMENT_BYTES,
        };
        return Ok(CliArgs {
            config: placeholder,
            once_status: true,
            help: true,
            ipc_send_socket: None,
        });
    }
    if args.first().map(String::as_str) == Some("--ipc-send") {
        if args.len() != 2 || args[1].is_empty() || args[1].starts_with("--") {
            return Err(format!("expected '--ipc-send <socket>'; usage: {USAGE}"));
        }
        let sock = PathBuf::from(&args[1]);
        let placeholder = NodeConfig {
            node_id: "ipc-client".to_string(),
            role: Role::Site,
            data_dir: PathBuf::from("."),
            socket_path: sock.clone(),
            cells: Vec::new(),
            peers: Vec::new(),
            persist_segments: false,
            telemetry_policy: None,
            clearance_path: None,
            obligation_max_segment_bytes: DEFAULT_MAX_OBLIGATION_SEGMENT_BYTES,
        };
        return Ok(CliArgs {
            config: placeholder,
            once_status: false,
            help: false,
            ipc_send_socket: Some(sock),
        });
    }

    let mut role: Option<Role> = None;
    let mut node_id: Option<String> = None;
    let mut data_dir: Option<PathBuf> = None;
    let mut socket_path: Option<PathBuf> = None;
    let mut cells: Vec<String> = Vec::new();
    let mut peers: Vec<String> = Vec::new();
    let mut once_status = false;
    let mut persist_segments = true;
    let mut telemetry_site: Option<String> = None;
    let mut telemetry_max_batch: Option<usize> = None;
    let mut telemetry_ring_capacity: Option<usize> = None;
    let mut telemetry_stride: Option<usize> = None;
    let mut clearance_path: Option<PathBuf> = None;
    let mut obligation_max_segment_bytes: u64 = DEFAULT_MAX_OBLIGATION_SEGMENT_BYTES;

    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "--role" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --role".to_string())?;
                role = Some(parse_role(v).map_err(|e| e.to_string())?);
            }
            "--node-id" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --node-id".to_string())?;
                node_id = Some(v.clone());
            }
            "--data-dir" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --data-dir".to_string())?;
                data_dir = Some(PathBuf::from(v));
            }
            "--socket" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --socket".to_string())?;
                socket_path = Some(PathBuf::from(v));
            }
            "--cell" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --cell".to_string())?;
                cells.push(v.clone());
            }
            "--peer" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --peer".to_string())?;
                peers.push(v.clone());
            }
            "--once-status" => {
                once_status = true;
            }
            "--in-memory" => {
                persist_segments = false;
            }
            "--clearance" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.trim().is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --clearance".to_string())?;
                if clearance_path.replace(PathBuf::from(v)).is_some() {
                    return Err("duplicate --clearance".to_string());
                }
            }
            "--obligation-max-segment-bytes" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| {
                        "missing value for --obligation-max-segment-bytes".to_string()
                    })?;
                obligation_max_segment_bytes = v
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --obligation-max-segment-bytes '{v}'"))?;
            }
            "--telemetry-site" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.trim().is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --telemetry-site".to_string())?;
                if telemetry_site.replace(v.clone()).is_some() {
                    return Err("duplicate --telemetry-site".to_string());
                }
            }
            "--telemetry-max-batch" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --telemetry-max-batch".to_string())?;
                let parsed = v
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --telemetry-max-batch '{v}'"))?;
                if telemetry_max_batch.replace(parsed).is_some() {
                    return Err("duplicate --telemetry-max-batch".to_string());
                }
            }
            "--telemetry-ring-capacity" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --telemetry-ring-capacity".to_string())?;
                let parsed = v
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --telemetry-ring-capacity '{v}'"))?;
                if telemetry_ring_capacity.replace(parsed).is_some() {
                    return Err("duplicate --telemetry-ring-capacity".to_string());
                }
            }
            "--telemetry-stride" => {
                i += 1;
                let v = args
                    .get(i)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| "missing value for --telemetry-stride".to_string())?;
                let parsed = v
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --telemetry-stride '{v}'"))?;
                if telemetry_stride.replace(parsed).is_some() {
                    return Err("duplicate --telemetry-stride".to_string());
                }
            }
            other => {
                return Err(format!("unknown argument '{other}'; usage: {USAGE}"));
            }
        }
        i += 1;
    }

    let role = role.ok_or_else(|| format!("missing required --role; usage: {USAGE}"))?;
    let node_id = node_id.ok_or_else(|| format!("missing required --node-id; usage: {USAGE}"))?;
    let data_dir =
        data_dir.ok_or_else(|| format!("missing required --data-dir; usage: {USAGE}"))?;
    let socket_path = socket_path.unwrap_or_else(|| data_dir.join("fmined.sock"));

    let telemetry_policy = match telemetry_site {
        Some(site_id) => Some(IngestPolicy {
            site_id,
            seal_interval_ns: DEFAULT_SEAL_INTERVAL_NS,
            max_segment_samples: DEFAULT_TELEMETRY_MAX_SEGMENT_SAMPLES,
            max_segment_bytes: DEFAULT_MAX_SEGMENT_BYTES,
            max_batch_admit_samples: telemetry_max_batch.unwrap_or(DEFAULT_TELEMETRY_MAX_BATCH),
            downsample_stride: telemetry_stride.unwrap_or(DEFAULT_TELEMETRY_STRIDE),
            ring_capacity_samples: telemetry_ring_capacity
                .unwrap_or(DEFAULT_TELEMETRY_RING_CAPACITY),
        }),
        None => {
            if telemetry_max_batch.is_some()
                || telemetry_ring_capacity.is_some()
                || telemetry_stride.is_some()
            {
                return Err(format!(
                    "--telemetry-max-batch/--telemetry-ring-capacity/--telemetry-stride require --telemetry-site; usage: {USAGE}"
                ));
            }
            None
        }
    };

    let config = NodeConfig {
        node_id,
        role,
        data_dir,
        socket_path,
        cells,
        peers,
        persist_segments,
        telemetry_policy,
        clearance_path,
        obligation_max_segment_bytes,
    };
    config.validate().map_err(|e| e.to_string())?;

    Ok(CliArgs {
        config,
        once_status,
        help: false,
        ipc_send_socket: None,
    })
}
