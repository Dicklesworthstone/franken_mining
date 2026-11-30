//! `fmined` node daemon binary (`BD-119`, plan §26.6–§26.7, §30.3).

use std::env;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use fmine_runtime::{HostWallClock, WallClock};
use fmine_service::config::{USAGE, parse_cli_args};
use fmine_service::node::FminedNode;

fn now_unix_ns() -> u64 {
    HostWallClock
        .now_ns()
        .ok()
        .and_then(|ns| u64::try_from(ns).ok())
        .unwrap_or(0)
}

fn main() -> ExitCode {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let parsed = match parse_cli_args(&raw_args) {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };
    if parsed.help {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }

    if let Some(socket_path) = parsed.ipc_send_socket {
        #[cfg(unix)]
        {
            use std::io::Read as _;
            let mut raw = Vec::new();
            let max = fmine_service::socket::MAX_IPC_LINE_BYTES;
            if let Err(e) = std::io::stdin()
                .take((max + 1) as u64)
                .read_to_end(&mut raw)
            {
                eprintln!("failed to read IPC request from stdin: {e}");
                return ExitCode::from(5);
            }
            if raw.len() > max {
                eprintln!("IPC request exceeds {max} byte limit");
                return ExitCode::from(3);
            }
            let Ok(text) = std::str::from_utf8(&raw) else {
                eprintln!("IPC request is not valid UTF-8");
                return ExitCode::from(3);
            };
            let line = text.trim();
            match fmine_service::socket::FminedClient::send_request(&socket_path, line) {
                Ok(reply) => {
                    println!("{reply}");
                    return ExitCode::SUCCESS;
                }
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::from(err.exit_code());
                }
            }
        }
        #[cfg(not(unix))]
        {
            let _ = socket_path;
            eprintln!("fmined --ipc-send requires Unix domain sockets");
            return ExitCode::from(5);
        }
    }

    let node = match FminedNode::boot(parsed.config, now_unix_ns()) {
        Ok(n) => n,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(err.exit_code());
        }
    };

    if parsed.once_status {
        println!("{}", node.status_json());
        return ExitCode::SUCCESS;
    }

    #[cfg(unix)]
    {
        let status = node.status_json();
        let shared = Arc::new(Mutex::new(node));
        let server = match fmine_service::socket::FminedServer::bind(shared) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("{err}");
                return ExitCode::from(err.exit_code());
            }
        };
        println!("{status}");
        match server.serve_until_shutdown() {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("{err}");
                ExitCode::from(err.exit_code())
            }
        }
    }

    #[cfg(not(unix))]
    {
        let _ = (node, Arc::new(Mutex::new(())));
        eprintln!("fmined Unix domain socket serving requires a Unix host; use --once-status");
        ExitCode::from(5)
    }
}
