//! Runs blocking work on an Oracle connection of its own that can be stopped:
//! the planner's and the import's.

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use oracledb::Connection;

use super::oracle::Link;
use super::oracle_relay::Relay;
use super::{DbError, Result};

/// Runs `work` on the connection. When `stop` ends first, the flag is set for
/// the work to check between calls and the running statement is interrupted. A
/// TLS connection has no interrupt, so only the flag stops it.
pub(super) async fn stoppable<T: Send + 'static>(
    link: &mut Link,
    stop: impl Future<Output = ()>,
    work: impl FnOnce(&Connection, &AtomicBool) -> T + Send + 'static,
) -> Result<T> {
    let interrupter = link.relay.as_ref().map(Relay::interrupter);
    let flag = Arc::new(AtomicBool::new(false));
    let (conn, seen) = (link.conn().clone(), flag.clone());
    let mut running = tokio::task::spawn_blocking(move || work(&conn, &seen));
    let finished = {
        let stop = pin!(stop);
        tokio::select! {
            biased;
            result = &mut running => Some(result),
            () = stop => None,
        }
    };
    let result = match finished {
        Some(result) => result,
        None => {
            flag.store(true, Ordering::SeqCst);
            if let Some(interrupter) = &interrupter {
                let _ = interrupter.interrupt();
            }
            running.await
        }
    };
    // An interrupt that arrived after the answer would be taken by the next call.
    if flag.load(Ordering::SeqCst) && link.call(Connection::ping).await.is_err() {
        let _ = link.call(Connection::ping).await;
    }
    result.map_err(|_| DbError::other("The Oracle driver stopped unexpectedly"))
}
