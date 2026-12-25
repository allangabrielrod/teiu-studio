//! A SOCKS5 port on 127.0.0.1 that leads through an SSH tunnel.
//!
//! The MongoDB driver takes no stream of the app's own, but it can use a proxy.
//! It then names the server it wants, so TLS checks the certificate against the
//! database's host name and replica set members are reached through the tunnel.
//! Only who knows the random credentials made for one session can use the port.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};

use crate::drivers::{DbError, Result};
use crate::ssh::{Forward, Tunnel};

const VERSION: u8 = 5;
/// The user name and password method of RFC 1929.
const WITH_PASSWORD: u8 = 2;

/// Closes, with the connections made to it, when dropped.
pub struct Proxy {
    address: SocketAddr,
    pub user: String,
    pub password: String,
    failure: Arc<Mutex<Option<DbError>>>,
    accepting: JoinHandle<()>,
    tunnel: Arc<Tunnel>,
}

impl Proxy {
    pub async fn open(tunnel: Tunnel) -> Result<Self> {
        let unopened = |e: std::io::Error| {
            DbError::other("Could not open a local port for the SSH tunnel: {0}").arg(e)
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(unopened)?;
        let address = listener.local_addr().map_err(unopened)?;
        let user = uuid::Uuid::new_v4().simple().to_string();
        let password = uuid::Uuid::new_v4().simple().to_string();
        let failure = Arc::new(Mutex::new(None));
        let tunnel = Arc::new(tunnel);
        let (tunnel, login, failed) = (
            tunnel.clone(),
            Arc::new((user.clone(), password.clone())),
            failure.clone(),
        );
        let kept = tunnel.clone();
        let accepting = tokio::spawn(async move {
            let mut relays = JoinSet::new();
            while let Ok((socket, _)) = listener.accept().await {
                while relays.try_join_next().is_some() {}
                let (tunnel, login, failed) = (tunnel.clone(), login.clone(), failed.clone());
                relays.spawn(async move {
                    // A broken connection is reported by the driver at its other end.
                    let _ = serve(socket, &tunnel, &login, &failed).await;
                });
            }
        });
        Ok(Self {
            address,
            user,
            password,
            failure,
            accepting,
            tunnel: kept,
        })
    }

    /// A plain port to one server, for a client tool that takes no proxy.
    pub async fn forward(&self, host: &str, port: u16) -> Result<Forward> {
        self.tunnel.forward(host, port).await
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Why the tunnel could not carry a connection, if it could not.
    pub fn failure(&self) -> Option<DbError> {
        self.failure.lock().ok().and_then(|mut slot| slot.take())
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

async fn serve(
    mut socket: TcpStream,
    tunnel: &Tunnel,
    (user, password): &(String, String),
    failure: &Mutex<Option<DbError>>,
) -> std::io::Result<()> {
    if socket.read_u8().await? != VERSION {
        return Ok(());
    }
    let methods = read_field(&mut socket).await?;
    if !methods.contains(&WITH_PASSWORD) {
        return socket.write_all(&[VERSION, 0xff]).await;
    }
    socket.write_all(&[VERSION, WITH_PASSWORD]).await?;
    // The version of the sign-in, then the two fields.
    socket.read_u8().await?;
    let given_user = read_field(&mut socket).await?;
    let given_password = read_field(&mut socket).await?;
    if given_user != user.as_bytes() || given_password != password.as_bytes() {
        return socket.write_all(&[1, 1]).await;
    }
    socket.write_all(&[1, 0]).await?;

    let mut request = [0; 4];
    socket.read_exact(&mut request).await?;
    let [_, command, _, kind] = request;
    let host = match kind {
        1 => {
            let mut bytes = [0; 4];
            socket.read_exact(&mut bytes).await?;
            std::net::Ipv4Addr::from(bytes).to_string()
        }
        3 => String::from_utf8_lossy(&read_field(&mut socket).await?).into_owned(),
        4 => {
            let mut bytes = [0; 16];
            socket.read_exact(&mut bytes).await?;
            std::net::Ipv6Addr::from(bytes).to_string()
        }
        _ => return Ok(()),
    };
    let port = socket.read_u16().await?;
    let answer = |status| [VERSION, status, 0, 1, 0, 0, 0, 0, 0, 0];
    // Only CONNECT is needed.
    if command != 1 {
        return socket.write_all(&answer(7)).await;
    }
    match tunnel.stream(&host, port).await {
        Ok(mut stream) => {
            socket.write_all(&answer(0)).await?;
            tokio::io::copy_bidirectional(&mut socket, &mut stream).await?;
            Ok(())
        }
        Err(error) => {
            if let Ok(mut slot) = failure.lock() {
                slot.get_or_insert(error);
            }
            socket.write_all(&answer(5)).await
        }
    }
}

/// A field preceded by its length in one byte.
async fn read_field(socket: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut field = vec![0; usize::from(socket.read_u8().await?)];
    socket.read_exact(&mut field).await?;
    Ok(field)
}
