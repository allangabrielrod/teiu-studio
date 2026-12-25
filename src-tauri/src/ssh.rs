//! SSH tunnel to a database behind another host.
//!
//! Each of the app's database connections is a `direct-tcpip` channel used
//! directly as the socket, so no local port is opened for them and no other
//! program on this computer can ride the tunnel.
//!
//! A program that opens its own connections, such as `pg_dump`, needs a
//! [`Forward`]: a port on 127.0.0.1 that exists only while that program runs.
//!
//! The server's host key is checked against the app's own `known_hosts` and the
//! user's. An unknown key is only recorded when the user confirms its
//! fingerprint; a changed or revoked one is always refused.
//!
//! A host certificate is accepted in place of that confirmation when it is signed
//! by an authority the user listed on a `@cert-authority` line of those files.
//! It never replaces a recorded key: a host that has one must still present it.

use std::borrow::Cow;
use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use russh::client::{self, Handle, Msg};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::ssh_key::certificate::CertType;
use russh::keys::ssh_key::{HashAlg, PublicKey};
use russh::keys::{
    Algorithm, Certificate, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate,
};
use russh::{AgentAuthError, ChannelOpenFailure, ChannelStream, Preferred};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};

use crate::drivers::{DbError, ErrorKind, HostKey, Result, Ssh, SshMethod};

const TIMEOUT: Duration = Duration::from_secs(10);
const KEEPALIVE: Duration = Duration::from_secs(30);
/// An agent may wait for the user to approve the use of a key.
const APPROVAL: Duration = Duration::from_secs(60);

/// What is needed to open a tunnel and is not part of the profile.
#[derive(Default)]
pub struct SshAccess {
    /// Passphrase of the private key file; empty when it has none.
    pub passphrase: String,
    /// Password of the SSH user, for password sign-in.
    pub password: String,
    /// Socket of the running `ssh-agent`, a named pipe on Windows.
    pub agent: Option<PathBuf>,
    /// `known_hosts` files that are trusted.
    pub known_hosts: Vec<PathBuf>,
}

/// An authenticated SSH connection. It closes when dropped along with every
/// stream opened through it.
pub struct Tunnel {
    handle: Arc<Handle<Verifier>>,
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
    /// A certificate from a trusted authority that does not hold up.
    Certificate(&'static str),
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
            } => {
                let mut error = detailed(
                    "The SSH server's host key has changed. Someone may be intercepting the connection",
                    "Received {0}. The recorded key is on line {1} of {2}. Remove that line only if you know why the key changed.",
                );
                error.values.detail_args =
                    vec![fingerprint, line.to_string(), file.display().to_string()];
                error
            }
            Self::Revoked => failed("The SSH server's host key is marked as revoked"),
            Self::Certificate(reason) => failed(reason),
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

/// A `known_hosts` pattern, where `*` stands for any text and `?` for one
/// character.
fn glob(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => (0..=name.len()).any(|skip| glob(rest, &name[skip..])),
        Some((&first, rest)) => name
            .split_first()
            .is_some_and(|(&c, name)| (first == b'?' || first == c) && glob(rest, name)),
    }
}

/// Whether a comma-separated pattern list names `host`. A `!` pattern that
/// matches rules the host out.
fn listed(host: &str, patterns: &str) -> bool {
    let mut found = false;
    for pattern in patterns.to_lowercase().split(',') {
        match pattern.strip_prefix('!') {
            Some(excluded) if glob(excluded.as_bytes(), host.as_bytes()) => return false,
            Some(_) => {}
            None => found |= glob(pattern.as_bytes(), host.as_bytes()),
        }
    }
    found
}

/// The certificate authorities the user trusts for a host, from the
/// `@cert-authority` lines of the files.
fn authorities(host: &str, port: u16, files: &[PathBuf]) -> Vec<PublicKey> {
    let name = if port == 22 {
        host.to_owned()
    } else {
        format!("[{host}]:{port}")
    };
    files
        .iter()
        .filter_map(|f| fs::read_to_string(f).ok())
        .flat_map(|text| {
            text.lines()
                .filter_map(|line| {
                    let mut words = line.split_whitespace();
                    if words.next()? != "@cert-authority" || !listed(&name, words.next()?) {
                        return None;
                    }
                    let key = format!("{} {}", words.next()?, words.next()?);
                    PublicKey::from_openssh(&key).ok()
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// What the library leaves to the caller: who signed the certificate, whether
/// that signature is good, when it is valid and for which host.
fn check_certificate(
    certificate: &Certificate,
    host: &str,
    authority: &PublicKey,
    now: u64,
) -> std::result::Result<(), &'static str> {
    const INVALID: &str = "The SSH server's host certificate is not valid";
    // Signatures made with SHA-1 or DSA are too weak to vouch for a server.
    let weak = matches!(
        certificate.signature().algorithm(),
        Algorithm::Dsa | Algorithm::Rsa { hash: None }
    );
    // No critical option is defined for hosts, and an unknown one means refusal.
    if weak
        || certificate.cert_type() != CertType::Host
        || !certificate.critical_options().is_empty()
    {
        return Err(INVALID);
    }
    if now < certificate.valid_after() || now >= certificate.valid_before() {
        return Err("The SSH server's host certificate has expired or is not valid yet");
    }
    certificate
        .validate_at(now, [&authority.fingerprint(HashAlg::Sha256)])
        .map_err(|_| INVALID)?;
    // A certificate with no principals would be good for every host.
    if !certificate.valid_principals().iter().any(|p| p == host) {
        return Err("The SSH server's host certificate was not issued for this host name");
    }
    Ok(())
}

/// Like [`verify`] for the key inside a certificate, except that a trusted
/// authority can vouch for a host that has no recorded key.
fn verify_certificate(
    host: &str,
    port: u16,
    certificate: &Certificate,
    files: &[PathBuf],
) -> std::result::Result<(), Rejection> {
    let key = PublicKey::new(certificate.public_key().clone(), "");
    let signer = PublicKey::new(certificate.signature_key().clone(), "");
    if revoked(&signer, files) {
        return Err(Rejection::Revoked);
    }
    match verify(host, port, &key, files) {
        Err(Rejection::Unknown(offer)) => {
            let trusted = authorities(host, port, files);
            match trusted.iter().find(|a| a.key_data() == signer.key_data()) {
                Some(authority) => {
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(u64::MAX, |d| d.as_secs());
                    check_certificate(certificate, host, authority, now)
                        .map_err(Rejection::Certificate)
                }
                // Signed by someone else: the key stands on its own.
                None => Err(Rejection::Unknown(offer)),
            }
        }
        verdict => verdict,
    }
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
        let verdict = match presented {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                verify(&self.host, self.port, key, &self.files)
            }
            PublicKeyOrCertificate::Certificate(certificate) => {
                verify_certificate(&self.host, self.port, certificate, &self.files)
            }
        };
        Ok(match verdict {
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
/// presents the one already trusted. A certificate is only asked for when the
/// user listed an authority for a host with no recorded key: asking a recorded
/// host could make it present another key than the one trusted.
fn preferred(known: &[(PathBuf, usize, PublicKey)], has_authority: bool) -> Preferred {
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
    if has_authority && known.is_empty() {
        preferred.host_key_certificates = algorithms
            .iter()
            .filter(|a| !matches!(a, Algorithm::Dsa | Algorithm::Rsa { hash: None }))
            .cloned()
            .collect::<Vec<_>>()
            .into();
    }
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

/// Where `ssh-agent` listens on this computer, if anywhere.
pub fn default_agent() -> Option<PathBuf> {
    #[cfg(windows)]
    return Some(PathBuf::from(r"\\.\pipe\openssh-ssh-agent"));
    #[cfg(not(windows))]
    std::env::var_os("SSH_AUTH_SOCK")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

type Agent = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

/// What signs in to the server, made ready before connecting to it.
enum Credential {
    Key(Box<PrivateKey>),
    Agent(Agent, Vec<AgentIdentity>),
    Password(String),
}

async fn agent_at(socket: &Path) -> std::result::Result<Agent, russh::keys::Error> {
    #[cfg(unix)]
    return Ok(AgentClient::connect_uds(socket).await?.dynamic());
    #[cfg(windows)]
    return Ok(AgentClient::connect_named_pipe(socket).await?.dynamic());
}

async fn credential(ssh: &Ssh, access: &SshAccess) -> Result<Credential> {
    match ssh.method {
        SshMethod::Key => {
            let key = load_key(&ssh.key_file, &access.passphrase)?;
            Ok(Credential::Key(Box::new(key)))
        }
        SshMethod::Password if access.password.is_empty() => Err(failed("Enter the SSH password")),
        SshMethod::Password => Ok(Credential::Password(access.password.clone())),
        SshMethod::Agent => {
            let socket = access
                .agent
                .as_deref()
                .ok_or_else(|| failed("No SSH agent is running"))?;
            let unreachable = |e| detailed("Could not reach the SSH agent", e);
            let mut agent = agent_at(socket).await.map_err(unreachable)?;
            let identities = agent.request_identities().await.map_err(unreachable)?;
            if identities.is_empty() {
                return Err(failed("The SSH agent has no keys"));
            }
            Ok(Credential::Agent(agent, identities))
        }
    }
}

fn lost(error: impl ToString) -> DbError {
    detailed("Could not sign in to the SSH server", error)
}

async fn sign_in(handle: &mut Handle<Verifier>, user: &str, credential: Credential) -> Result<()> {
    match credential {
        Credential::Key(key) => {
            let hash = handle.best_supported_rsa_hash().await.map_err(lost)?;
            let key = PrivateKeyWithHashAlg::new(Arc::new(*key), hash.flatten());
            let answer = handle
                .authenticate_publickey(user, key)
                .await
                .map_err(lost)?;
            if !answer.success() {
                return Err(failed("The SSH server refused the user or key"));
            }
        }
        Credential::Password(password) => {
            let answer = handle
                .authenticate_password(user, password)
                .await
                .map_err(lost)?;
            if !answer.success() {
                // Also what a server with password sign-in turned off answers.
                return Err(failed("The SSH server refused the user or password"));
            }
        }
        Credential::Agent(mut agent, identities) => {
            let hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(lost)?
                .flatten();
            // The first key the server accepts wins, as with OpenSSH.
            for identity in identities {
                let answer = match identity {
                    AgentIdentity::PublicKey { key, .. } => {
                        handle
                            .authenticate_publickey_with(user, key, hash, &mut agent)
                            .await
                    }
                    AgentIdentity::Certificate { certificate, .. } => {
                        handle
                            .authenticate_certificate_with(user, certificate, hash, &mut agent)
                            .await
                    }
                };
                match answer {
                    Ok(answer) if answer.success() => return Ok(()),
                    Ok(_) => {}
                    // The agent would not sign with this key; try the next.
                    Err(AgentAuthError::Key(_)) => {}
                    Err(error) => return Err(lost(error)),
                }
            }
            return Err(failed(
                "The SSH server did not accept any key from the SSH agent",
            ));
        }
    }
    Ok(())
}

impl Tunnel {
    pub async fn open(ssh: &Ssh, access: &SshAccess) -> Result<Self> {
        let late = |_| failed("The SSH server did not answer in time");
        let (mut handle, credential) = tokio::time::timeout(TIMEOUT, Self::reach(ssh, access))
            .await
            .map_err(late)??;
        let limit = match ssh.method {
            SshMethod::Agent => APPROVAL,
            SshMethod::Key | SshMethod::Password => TIMEOUT,
        };
        tokio::time::timeout(limit, sign_in(&mut handle, &ssh.user, credential))
            .await
            .map_err(late)??;
        Ok(Self {
            handle: Arc::new(handle),
        })
    }

    /// Connects and checks the host key. Nothing secret is sent yet.
    async fn reach(ssh: &Ssh, access: &SshAccess) -> Result<(Handle<Verifier>, Credential)> {
        let host = normalize(&ssh.host)?;
        let credential = credential(ssh, access).await?;
        let known =
            recorded(&host, ssh.port, &access.known_hosts).map_err(Rejection::into_error)?;
        let has_authority = !authorities(&host, ssh.port, &access.known_hosts).is_empty();
        let mut config = client::Config::default();
        config.preferred = preferred(&known, has_authority);
        config.keepalive_interval = Some(KEEPALIVE);
        let rejection = Arc::new(Mutex::new(None));
        let verifier = Verifier {
            host: host.clone(),
            port: ssh.port,
            files: access.known_hosts.clone(),
            rejection: rejection.clone(),
        };
        let handle = client::connect(Arc::new(config), (host.as_str(), ssh.port), verifier)
            .await
            .map_err(
                |error| match rejection.lock().ok().and_then(|mut slot| slot.take()) {
                    Some(rejection) => rejection.into_error(),
                    None => detailed("Could not connect to the SSH server", error),
                },
            )?;
        Ok((handle, credential))
    }

    /// A stream to `host:port` as the SSH server sees it.
    pub async fn stream(&self, host: &str, port: u16) -> Result<ChannelStream<Msg>> {
        channel(&self.handle, host, port).await
    }

    /// Listens on a port of 127.0.0.1 that leads to `host:port`, for a program
    /// that cannot be handed a stream.
    ///
    /// Any user or program of this computer can connect to it until it is
    /// dropped, and reaches the server as the SSH server would; only the server's
    /// own authentication stands in the way. Keep it no longer than needed.
    pub async fn forward(&self, host: &str, port: u16) -> Result<Forward> {
        self.listen(host, port, false).await
    }

    /// As [`Tunnel::forward`], for a single connection: the port closes as soon
    /// as it is made. A driver that cannot be handed a stream uses it, so that
    /// no port stays open for as long as its session does.
    pub async fn forward_once(&self, host: &str, port: u16) -> Result<Forward> {
        self.listen(host, port, true).await
    }

    async fn listen(&self, host: &str, port: u16, once: bool) -> Result<Forward> {
        let unopened = |e| detailed("Could not open a local port for the SSH tunnel", e);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(unopened)?;
        let address = listener.local_addr().map_err(unopened)?;
        let failure = Arc::new(Mutex::new(None));
        let accepting = tokio::spawn(accept(
            listener,
            self.handle.clone(),
            host.to_owned(),
            port,
            once,
            failure.clone(),
        ));
        Ok(Forward {
            address,
            failure,
            accepting,
        })
    }
}

async fn channel(handle: &Handle<Verifier>, host: &str, port: u16) -> Result<ChannelStream<Msg>> {
    let open = handle.channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0);
    let channel = tokio::time::timeout(TIMEOUT, open)
        .await
        .map_err(|_| failed("The SSH tunnel did not answer in time"))?
        .map_err(|error| match error {
            // The tunnel works; what failed is on the database's side.
            russh::Error::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed) => DbError::new(
                ErrorKind::Connection,
                "The SSH server could not reach the database at {0}:{1}",
            )
            .arg(host)
            .arg(port),
            russh::Error::ChannelOpenFailure(_) => {
                detailed("The SSH server does not allow the tunnel", error)
            }
            _ => detailed("The SSH tunnel is closed", error),
        })?;
    Ok(channel.into_stream())
}

/// Carries each connection to the listener over a channel of its own. Stopping
/// this task closes the listener and every connection.
async fn accept(
    listener: TcpListener,
    handle: Arc<Handle<Verifier>>,
    host: String,
    port: u16,
    once: bool,
    failure: Arc<Mutex<Option<DbError>>>,
) {
    if once {
        if let Ok((socket, _)) = listener.accept().await {
            drop(listener);
            relay(socket, &handle, &host, port, &failure).await;
        }
        return;
    }
    let mut relays = JoinSet::new();
    while let Ok((socket, _)) = listener.accept().await {
        while relays.try_join_next().is_some() {}
        let (handle, host, failure) = (handle.clone(), host.clone(), failure.clone());
        relays.spawn(async move { relay(socket, &handle, &host, port, &failure).await });
    }
}

async fn relay(
    mut socket: TcpStream,
    handle: &Handle<Verifier>,
    host: &str,
    port: u16,
    failure: &Mutex<Option<DbError>>,
) {
    match channel(handle, host, port).await {
        // A connection that breaks is reported by the program at its other end.
        Ok(mut stream) => {
            let _ = tokio::io::copy_bidirectional(&mut socket, &mut stream).await;
        }
        // Recorded before the socket closes, so it is there when the program ends.
        Err(error) => {
            if let Ok(mut slot) = failure.lock() {
                slot.get_or_insert(error);
            }
        }
    }
}

/// A local port that leads through a tunnel. It closes when dropped, along with
/// the connections made to it.
pub struct Forward {
    address: SocketAddr,
    failure: Arc<Mutex<Option<DbError>>>,
    accepting: JoinHandle<()>,
}

impl Forward {
    /// Where it listens, always on 127.0.0.1.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Why the tunnel could not carry a connection made to it, if it could not.
    pub fn failure(&self) -> Option<DbError> {
        self.failure.lock().ok().and_then(|mut slot| slot.take())
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_list_names_a_host_that_a_wildcard_matches() {
        // Act
        let found = listed("db.example.com", "*.other.net,*.example.com");

        // Assert
        assert!(found);
    }

    #[test]
    fn a_pattern_list_rules_out_a_negated_host() {
        // Act
        let found = listed("db.example.com", "*.example.com,!db.*");

        // Assert
        assert!(!found);
    }

    #[test]
    fn a_pattern_list_does_not_name_a_host_no_pattern_matches() {
        // Act
        let found = listed("db.example.com.evil.net", "*.example.com");

        // Assert
        assert!(!found);
    }

    #[test]
    fn asks_an_unknown_host_with_an_authority_for_a_certificate() {
        // Act
        let preferred = preferred(&[], true);

        // Assert
        assert!(!preferred.host_key_certificates.is_empty());
    }

    #[test]
    fn asks_a_recorded_host_for_no_certificate() {
        // Arrange
        let key =
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
        let known = [(PathBuf::new(), 1, PublicKey::from_openssh(key).unwrap())];

        // Act
        let preferred = preferred(&known, true);

        // Assert
        assert!(preferred.host_key_certificates.is_empty());
    }

    #[test]
    fn asks_for_no_certificate_without_an_authority() {
        // Act
        let preferred = preferred(&[], false);

        // Assert
        assert!(preferred.host_key_certificates.is_empty());
    }

    #[test]
    fn gives_the_values_of_a_changed_host_key_apart_from_the_text() {
        // Arrange
        let rejection = Rejection::Changed {
            fingerprint: "SHA256:abc".into(),
            file: PathBuf::from("known_hosts"),
            line: 3,
        };

        // Act
        let error = rejection.into_error();

        // Assert
        assert_eq!(error.values.detail_args, ["SHA256:abc", "3", "known_hosts"]);
    }
}
