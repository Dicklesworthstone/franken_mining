//! DESIGN (bd-2l8y). Cargo and the live CLI/daemon children share a working
//! directory. A relative path stays short even inside a deep worker checkout.
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn private_dir(root: &Path) -> std::io::Result<PathBuf> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let name = format!(
            ".fm-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let mut dir = root.join(&name);
        if dir.to_str().is_none() || SocketAddr::from_pathname(dir.join("s")).is_err() {
            dir = PathBuf::from(name);
        }
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {
                eprintln!(
                    "private pilot socket length = {} bytes",
                    dir.join("s").as_os_str().len()
                );
                return Ok(dir);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}
