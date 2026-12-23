//! SSH tunnel to a database behind another host.
//!
//! Each database connection is a `direct-tcpip` channel used directly as the
//! socket, so no local port is ever opened and no other program on this computer
//! can ride the tunnel.
//!
//! The server's host key is checked against the app's own `known_hosts` and the
//! user's. An unknown key is only recorded when the user confirms its
//! fingerprint; a changed or revoked one is always refused.

use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::client::{self, Handle, Msg};
use russh::keys::ssh_key::{HashAlg, PublicKey};
use russh::keys::{Algorithm, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{ChannelOpenFailure, ChannelStream, Preferred};

use crate::drivers::{DbError, ErrorKind, HostKey, Result, Ssh};

const TIMEOUT: Duration = Duration::from_secs(10);
const KEEPALIVE: Duration = Duration::from_secs(30);

/// What is needed to open a tunnel and is not part of the profile.
#[derive(Default)]
pub struct SshAccess {
    /// Passphrase of the private key file; empty when it has none.
    pub passphrase: String,
    /// `known_hosts` files that are trusted.
    pub known_hosts: Vec<PathBuf>,
}

/// An authenticated SSH connection. It closes when dropped along with every
/// stream opened through it.
pub struct Tunnel {
    handle: Handle<Verifier>,
}

fn failed(message: &str) -> DbError {
    DbError::new(ErrorKind::Ssh, message)
}

fn detailed(message: &str, detail: impl ToString) -> DbError {
    DbError {
        detail: Some(detail.to_string()),
        ..failed(message)
    }
}

/// Why a server key was not accepted.
#[derive(Debug)]
enum Rejection {
    Unknown(HostKey),
    Changed {
        fingerprint: String,
        file: PathBuf,
        line: usize,
    },
    Revoked,
    /// The files could not be read, so nothing can be trusted.
    Unreadable(String),
}

impl Rejection {
    fn into_error(self) -> DbError {
        match self {
            Self::Unknown(key) => DbError {
                host_key: Some(Box::new(key)),
                ..failed("The SSH server's host key is not known")
            },
            Self::Changed {
                fingerprint,
                file,
                line,
            } => detailed(
                "The SSH server's host key has changed. Someone may be intercepting the connection",
                format!(
                    "Received {fingerprint}. The recorded key is on line {line} of {}. \
                     Remove that line only if you know why the key changed.",
                    file.display()
                ),
            ),
            Self::Revoked => failed("The SSH server's host key is marked as revoked"),
            Self::Unreadable(reason) => detailed("Could not read the known hosts file", reason),
        }
    }
}

/// Host names are case-insensitive and recorded in lowercase, as OpenSSH does.
fn normalize(host: &str) -> Result<String> {
    let host = host.trim().to_lowercase();
    // Anything else could add lines or patterns to the known hosts file.
    let plain = |c: char| c.is_alphanumeric() || ".-_:%".contains(c);
    if host.is_empty() || !host.chars().all(plain) {
        return Err(failed("The SSH host name is not valid"));
    }
    Ok(host)
}

/// The keys recorded for a host, with the file and line of each.
fn recorded(
    host: &str,
    port: u16,
    files: &[PathBuf],
) -> std::result::Result<Vec<(PathBuf, usize, PublicKey)>, Rejection> {
    let mut keys = Vec::new();
    for file in files {
        let found = russh::keys::known_hosts::known_host_keys_path(host, port, file)
            .map_err(|e| Rejection::Unreadable(format!("{}: {e}", file.display())))?;
        keys.extend(
            found
                .into_iter()
                .map(|(line, key)| (file.clone(), line, key)),
        );
    }
    Ok(keys)
}

/// The library skips `@revoked` lines, so they are checked here. A revoked key
/// is refused whatever host the line names.
fn revoked(key: &PublicKey, files: &[PathBuf]) -> bool {
    let Ok(line) = key.to_openssh() else {
        return true;
    };
    let Some(blob) = line.split_whitespace().nth(1) else {
        return true;
    };
    files
        .iter()
        .filter_map(|f| fs::read_to_string(f).ok())
        .any(|text| {
            text.lines().any(|l| {
                l.trim_start().starts_with("@revoked") && l.split_whitespace().any(|w| w == blob)
            })
        })
}

fn verify(
    host: &str,
    port: u16,
    key: &PublicKey,
    files: &[PathBuf],
) -> std::result::Result<(), Rejection> {
    if revoked(key, files) {
        return Err(Rejection::Revoked);
    }
    let known = recorded(host, port, files)?;
    if known.iter().any(|(_, _, k)| k.key_data() == key.key_data()) {
        return Ok(());
    }
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    // A recorded host presenting any other key counts as changed, even one of
    // another type: it must not be offered for trust as if the host were new.
    Err(match known.into_iter().next() {
        Some((file, line, _)) => Rejection::Changed {
            fingerprint,
            file,
            line,
        },
        None => Rejection::Unknown(HostKey {
            host: host.to_owned(),
            port,
            fingerprint,
            key: key
                .to_openssh()
                .map_err(|e| Rejection::Unreadable(e.to_string()))?,
        }),
    })
}

/// Records a key the user confirmed, unless the host already has another one.
pub fn trust(host_key: &HostKey, file: &Path, files: &[PathBuf]) -> Result<()> {
    let host = normalize(&host_key.host)?;
    let key = PublicKey::from_openssh(&host_key.key)
        .map_err(|_| failed("The SSH host key is not valid"))?;
    match verify(&host, host_key.port, &key, files) {
        Ok(()) => Ok(()),
        Err(Rejection::Unknown(_)) => {
            russh::keys::known_hosts::learn_known_hosts_path(&host, host_key.port, &key, file)
                .map_err(|e| detailed("Could not save the SSH host key", e))
        }
        Err(rejection) => Err(rejection.into_error()),
    }
}

struct Verifier {
    host: String,
    port: u16,
    files: Vec<PathBuf>,
    rejection: Arc<Mutex<Option<Rejection>>>,
}

impl client::Handler for Verifier {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        presented: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        // Certificates are never asked for, so none is accepted.
        let PublicKeyOrCertificate::PublicKey { key, .. } = presented else {
            return Ok(false);
        };
        Ok(match verify(&self.host, self.port, key, &self.files) {
            Ok(()) => true,
            Err(rejection) => {
                if let Ok(mut slot) = self.rejection.lock() {
                    *slot = Some(rejection);
                }
                false
            }
        })
    }
}

/// Asks for the recorded kinds of key first, so a server with several keys
/// presents the one already trusted.
fn preferred(known: &[(PathBuf, usize, PublicKey)]) -> Preferred {
    let mut preferred = Preferred::default();
    let mut algorithms: Vec<Algorithm> = preferred.key.to_vec();
    algorithms.sort_by_key(|offered| {
        !known.iter().any(|(_, _, k)| {
            matches!(
                (k.algorithm(), offered),
                (Algorithm::Rsa { .. }, Algorithm::Rsa { .. })
            ) || k.algorithm() == *offered
        })
    });
    preferred.key = Cow::Owned(algorithms);
    preferred
}

fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// The library's errors are left out on purpose: nothing about the key's
/// content or passphrase may reach a message.
fn load_key(path: &str, passphrase: &str) -> Result<PrivateKey> {
    let text = fs::read_to_string(expand_home(path.trim()))
        .map_err(|e| detailed("Could not open the private key file", e.kind()))?;
    let secret = Some(passphrase).filter(|p| !p.is_empty());
    russh::keys::decode_secret_key(&text, secret).map_err(|e| match e {
        russh::keys::Error::KeyIsEncrypted => failed("The private key needs a passphrase"),
        _ if secret.is_some() => failed("Could not read the private key. Check the passphrase"),
        _ => failed("Could not read the private key file"),
    })
}

impl Tunnel {
    pub async fn open(ssh: &Ssh, access: &SshAccess) -> Result<Self> {
        tokio::time::timeout(TIMEOUT, Self::authenticate(ssh, access))
            .await
            .map_err(|_| failed("The SSH server did not answer in time"))?
    }

    async fn authenticate(ssh: &Ssh, access: &SshAccess) -> Result<Self> {
        let host = normalize(&ssh.host)?;
        let key = load_key(&ssh.key_file, &access.passphrase)?;
        let known =
            recorded(&host, ssh.port, &access.known_hosts).map_err(Rejection::into_error)?;
        let mut config = client::Config::default();
        config.preferred = preferred(&known);
        config.keepalive_interval = Some(KEEPALIVE);
        let rejection = Arc::new(Mutex::new(None));
        let verifier = Verifier {
            host: host.clone(),
            port: ssh.port,
            files: access.known_hosts.clone(),
            rejection: rejection.clone(),
        };
        let mut handle = client::connect(Arc::new(config), (host.as_str(), ssh.port), verifier)
            .await
            .map_err(
                |error| match rejection.lock().ok().and_then(|mut slot| slot.take()) {
                    Some(rejection) => rejection.into_error(),
                    None => detailed("Could not connect to the SSH server", error),
                },
            )?;
        let lost = |e: russh::Error| detailed("Could not sign in to the SSH server", e);
        let hash = handle.best_supported_rsa_hash().await.map_err(lost)?;
        let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash.flatten());
        let answer = handle
            .authenticate_publickey(&ssh.user, key)
            .await
            .map_err(lost)?;
        if !answer.success() {
            return Err(failed("The SSH server refused the user or key"));
        }
        Ok(Self { handle })
    }

    /// A stream to `host:port` as the SSH server sees it.
    pub async fn stream(&self, host: &str, port: u16) -> Result<ChannelStream<Msg>> {
        let open = self
            .handle
            .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0);
        let channel = tokio::time::timeout(TIMEOUT, open)
            .await
            .map_err(|_| failed("The SSH tunnel did not answer in time"))?
            .map_err(|error| match error {
                // The tunnel works; what failed is on the database's side.
                russh::Error::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed) => {
                    DbError::new(
                        ErrorKind::Connection,
                        format!("The SSH server could not reach the database at {host}:{port}"),
                    )
                }
                russh::Error::ChannelOpenFailure(_) => {
                    detailed("The SSH server does not allow the tunnel", error)
                }
                _ => detailed("The SSH tunnel is closed", error),
            })?;
        Ok(channel.into_stream())
    }
}
