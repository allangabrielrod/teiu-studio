//! Whether the SQL Server of `dev/docker-compose.yml` is there. Its image does
//! not run on every computer, so without it those tests pass without running,
//! except in CI, where they fail.

use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

pub fn available() -> bool {
    let address = SocketAddr::from(([127, 0, 0, 1], 51433));
    if TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok() {
        return true;
    }
    let ci = std::env::var("CI").is_ok_and(|v| !matches!(v.as_str(), "" | "0" | "false"));
    assert!(!ci, "no SQL Server answers on {address}");
    eprintln!("skipped: no SQL Server answers on {address}");
    false
}
