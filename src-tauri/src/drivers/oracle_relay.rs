//! A port of 127.0.0.1 that carries one Oracle connection to its server.
//!
//! The driver has no call that stops a running statement, and takes no stream.
//! Standing between the two, the relay sends the server the interrupt that
//! Oracle Net defines, which the driver then answers as it does its own. It
//! also leads a connection into an SSH tunnel. TLS would hide the protocol from
//! it, and check the certificate against this computer's address, so a TLS
//! connection does not use one.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The packet the server answers a connection with.
const ACCEPT: u8 = 2;
const MARKER: u8 = 12;
const INTERRUPT: u8 = 3;
/// From this protocol version a packet's length takes four bytes, not two.
const LARGE_PACKETS_VERSION: u16 = 315;

#[derive(Default)]
struct Shared {
    /// The writing end to the server. Held while a whole packet is written, so
    /// the interrupt never lands inside one.
    server: Mutex<Option<TcpStream>>,
    /// Set once the server accepted with four-byte lengths.
    large: std::sync::atomic::AtomicBool,
    /// Why the server could not be reached.
    failure: Mutex<Option<String>>,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) struct Relay {
    address: SocketAddr,
    shared: Arc<Shared>,
}

impl Relay {
    /// Waits for one connection and carries it to `host:port`.
    pub(crate) fn open(host: String, port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let shared = Arc::new(Shared::default());
        let serving = shared.clone();
        thread::spawn(move || {
            let Ok((client, _)) = listener.accept() else {
                return;
            };
            drop(listener);
            if let Err(error) = serve(client, &host, port, &serving) {
                *locked(&serving.failure) = Some(error.to_string());
            }
        });
        Ok(Self { address, shared })
    }

    pub(crate) fn address(&self) -> SocketAddr {
        self.address
    }

    pub(crate) fn failure(&self) -> Option<String> {
        locked(&self.shared.failure).clone()
    }

    /// Asks the server to stop what the connection runs.
    pub(crate) fn interrupter(&self) -> Interrupter {
        Interrupter(self.shared.clone())
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        // Ends the wait for a connection that never came.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(200));
        if let Some(server) = locked(&self.shared.server).as_ref() {
            let _ = server.shutdown(Shutdown::Both);
        }
    }
}

#[derive(Clone)]
pub(crate) struct Interrupter(Arc<Shared>);

impl Interrupter {
    pub(crate) fn interrupt(&self) -> io::Result<()> {
        if !self.0.large.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(io::ErrorKind::NotConnected.into());
        }
        let mut server = locked(&self.0.server);
        let server = server.as_mut().ok_or(io::ErrorKind::NotConnected)?;
        // Length, type, flags, checksum and the marker itself.
        server.write_all(&[0, 0, 0, 11, MARKER, 0, 0, 0, 1, 0, INTERRUPT])
    }
}

fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for address in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
    }
    Err(last)
}

fn serve(client: TcpStream, host: &str, port: u16, shared: &Arc<Shared>) -> io::Result<()> {
    let server = connect(host, port).inspect_err(|_| {
        let _ = client.shutdown(Shutdown::Both);
    })?;
    client.set_nodelay(true)?;
    server.set_nodelay(true)?;
    *locked(&shared.server) = Some(server.try_clone()?);
    let (from_server, to_client) = (server, client.try_clone()?);
    let answering = shared.clone();
    let back = thread::spawn(move || {
        let _ = answers(&from_server, &to_client, &answering);
        let _ = to_client.shutdown(Shutdown::Both);
        let _ = from_server.shutdown(Shutdown::Both);
    });
    let _ = requests(&client, shared);
    let _ = client.shutdown(Shutdown::Both);
    if let Some(server) = locked(&shared.server).take() {
        let _ = server.shutdown(Shutdown::Both);
    }
    let _ = back.join();
    Ok(())
}

/// Forwards the driver's packets, each written whole.
fn requests(mut client: &TcpStream, shared: &Shared) -> io::Result<()> {
    let mut packet = vec![0; 8];
    loop {
        packet.resize(8, 0);
        client.read_exact(&mut packet)?;
        let length = if shared.large.load(std::sync::atomic::Ordering::SeqCst) {
            u32::from_be_bytes([packet[0], packet[1], packet[2], packet[3]]) as usize
        } else {
            usize::from(u16::from_be_bytes([packet[0], packet[1]]))
        };
        // A connection's packets are at most 2 MiB.
        if !(8..=4 * 1024 * 1024).contains(&length) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        packet.resize(length, 0);
        client.read_exact(&mut packet[8..])?;
        match locked(&shared.server).as_mut() {
            Some(server) => server.write_all(&packet)?,
            None => return Ok(()),
        }
    }
}

/// Forwards the server's bytes, noting how the connection was accepted.
fn answers(mut server: &TcpStream, mut client: &TcpStream, shared: &Shared) -> io::Result<()> {
    let mut buffer = [0; 16 * 1024];
    // The first bytes of the first packets, until the accept is seen.
    let mut start = Vec::new();
    let mut accepted = false;
    loop {
        let read = server.read(&mut buffer)?;
        if read == 0 {
            return Ok(());
        }
        if !accepted {
            start.extend_from_slice(&buffer[..read]);
            while start.len() >= 10 {
                if start[4] == ACCEPT {
                    let version = u16::from_be_bytes([start[8], start[9]]);
                    shared.large.store(
                        version >= LARGE_PACKETS_VERSION,
                        std::sync::atomic::Ordering::SeqCst,
                    );
                    accepted = true;
                    start.clear();
                    break;
                }
                let length = usize::from(u16::from_be_bytes([start[0], start[1]])).max(8);
                if start.len() < length {
                    break;
                }
                start.drain(..length);
            }
        }
        client.write_all(&buffer[..read])?;
    }
}
