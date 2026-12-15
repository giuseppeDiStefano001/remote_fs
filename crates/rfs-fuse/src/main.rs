mod client;
mod fs;
mod inode;

use fuser::{Config, MountOption};
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(mount_point) = args.next().map(PathBuf::from) else {
        eprintln!("Used based: remote-fs <mount_point> [url_server]");
        std::process::exit(2);
    };
    let server = args
        .next()
        .unwrap_or_else(|| "http://127.0.0.1:3000".to_string());

    let fs = fs::RemoteFs::new(&server);

    let mut cfg = Config::default();
    cfg.mount_options.extend([
        MountOption::RO,
        MountOption::FSName("remote-fs".to_string()),
    ]);

    if let Err(e) = fuser::mount(fs, &mount_point, &cfg) {
        eprintln!("Mount failed: {e}");
        std::process::exit(1);
    }
}
