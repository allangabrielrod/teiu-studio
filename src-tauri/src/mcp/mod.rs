//! AI access over the Model Context Protocol. `teiu-studio mcp` is started by
//! an assistant and speaks on standard input and output, without a window. It
//! reads the saved connections and the permissions itself, and asks the running
//! app only for the user's approval, through [`bridge`].

pub mod activity;
mod backups;
pub mod bridge;
pub mod config;
mod engines;
mod files;
mod hidden;
mod library;
mod server;
pub mod service;
mod sql;
mod text;

use service::{Keyring, Service};

pub use server::serve;

/// Runs `teiu-studio mcp` and returns the process's exit code. Only the protocol
/// goes to standard output.
pub fn run_stdio() -> i32 {
    let Some(dir) = config::app_dir() else {
        eprintln!("teiu-studio: this user has no configuration folder");
        return 1;
    };
    let token = std::env::var(config::TOKEN_VARIABLE).unwrap_or_default();
    let service = Service::new(dir, Box::new(Keyring), token);
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("teiu-studio: {error}");
            return 1;
        }
    };
    let served = runtime.block_on(serve(service, tokio::io::stdin(), tokio::io::stdout()));
    // A read of standard input still blocks a thread, which must not be waited for.
    runtime.shutdown_background();
    match served {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("teiu-studio: {error}");
            1
        }
    }
}
