//! How `teiu-studio mcp` asks the running app for the user's approval: a Unix
//! socket or a Windows named pipe, both for this user only, and never a network
//! port. Both sides sign their messages with a secret the app writes in a file
//! only the user can read, so that neither a request nor an answer can be made
//! up by someone who cannot read it.
//!
//! Every failure means no.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;

use super::config::{hex, now_millis, random_secret};
use crate::drivers::{Engine, Environment};

/// How long the user has to answer.
pub const ANSWER_TIME: Duration = Duration::from_secs(60);
const MAX_LINE: u64 = 1 << 20;
const MAX_PENDING: usize = 8;
pub const KEY_FILE: &str = "mcp_bridge.json";

/// What the user is asked to approve. It runs exactly as written here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub assistant: String,
    pub connection: String,
    pub database: String,
    pub engine: Engine,
    pub environment: Environment,
    pub tool: String,
    pub statement: String,
    /// Rows the statement would change, when that is known.
    pub rows: Option<u64>,
}

/// A request waiting for the user, as the interface gets it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub id: String,
    #[serde(flatten)]
    pub request: Request,
    /// Milliseconds since the Unix epoch; after it the answer is no.
    pub expires_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Deny,
    /// Nobody answered in time.
    Timeout,
    /// The app is not running, its window is closed or hidden, or the bridge failed.
    Unavailable,
}

/// The window that asks the user.
pub trait Frontend: Send + Sync + 'static {
    /// Whether the user can see a dialog now.
    fn visible(&self) -> bool;
    fn ask(&self, approval: &Approval);
    /// The request is over, answered or not.
    fn closed(&self, id: &str);
}

/// The requests waiting in the running app.
#[derive(Default)]
pub struct Approvals {
    pending: Mutex<HashMap<String, (Approval, oneshot::Sender<bool>)>>,
    /// The interface has a dialog listening.
    ready: AtomicBool,
}

impl Approvals {
    fn pending(&self) -> MutexGuard<'_, HashMap<String, (Approval, oneshot::Sender<bool>)>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_ready(&self, ready: bool) {
        self.ready.store(ready, Ordering::SeqCst);
        if !ready {
            // Nothing is left to show them, so they are denied.
            self.pending().clear();
        }
    }

    /// Those waiting, the one that expires first at the front.
    pub fn waiting(&self) -> Vec<Approval> {
        let mut waiting: Vec<_> = self.pending().values().map(|(a, _)| a.clone()).collect();
        waiting.sort_by_key(|a| a.expires_at);
        waiting
    }

    /// The user's answer. `false` when the request no longer waits.
    pub fn answer(&self, id: &str, allow: bool) -> bool {
        match self.pending().remove(id) {
            Some((approval, sender)) => {
                now_millis() <= approval.expires_at && sender.send(allow).is_ok()
            }
            None => false,
        }
    }

    /// Shows a request and waits, at most `time`, for the answer.
    async fn decide(&self, request: Request, frontend: &dyn Frontend, time: Duration) -> Decision {
        if !self.ready.load(Ordering::SeqCst) || !frontend.visible() {
            return Decision::Unavailable;
        }
        let (sender, answer) = oneshot::channel();
        let approval = Approval {
            id: uuid::Uuid::new_v4().to_string(),
            request,
            expires_at: now_millis() + time.as_millis() as u64,
        };
        {
            let mut pending = self.pending();
            if pending.len() >= MAX_PENDING {
                return Decision::Unavailable;
            }
            pending.insert(approval.id.clone(), (approval.clone(), sender));
        }
        // Removes the request however this ends, a dropped connection included.
        struct Closing<'a>(&'a Approvals, &'a dyn Frontend, String);
        impl Drop for Closing<'_> {
            fn drop(&mut self) {
                self.0.pending().remove(&self.2);
                self.1.closed(&self.2);
            }
        }
        let _closing = Closing(self, frontend, approval.id.clone());
        frontend.ask(&approval);
        match tokio::time::timeout(time, answer).await {
            Ok(Ok(true)) => Decision::Allow,
            Ok(Ok(false)) => Decision::Deny,
            Ok(Err(_)) => Decision::Unavailable,
            Err(_) => Decision::Timeout,
        }
    }
}

/// What the app writes for the clients to read.
#[derive(Serialize, Deserialize)]
struct Key {
    secret: String,
    /// The socket's path, or the pipe's name.
    address: String,
}

#[derive(Serialize, Deserialize)]
struct Ask {
    nonce: String,
    /// The request as JSON text, so both sides sign the same bytes.
    request: String,
    mac: String,
}

#[derive(Serialize, Deserialize)]
struct Answer {
    decision: Decision,
    mac: String,
}

fn mac(secret: &str, parts: &[&str]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any length is a key");
    for part in parts {
        // The length first, so parts cannot run into each other.
        mac.update(&(part.len() as u64).to_le_bytes());
        mac.update(part.as_bytes());
    }
    mac
}

fn sign(secret: &str, parts: &[&str]) -> String {
    hex(&mac(secret, parts).finalize().into_bytes())
}

/// Compared in constant time.
fn signed(secret: &str, parts: &[&str], tag: &str) -> bool {
    let bytes: Option<Vec<u8>> = (tag.len().is_multiple_of(2) && tag.is_ascii())
        .then(|| {
            (0..tag.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&tag[at..at + 2], 16).ok())
                .collect()
        })
        .flatten();
    bytes.is_some_and(|bytes| mac(secret, parts).verify_slice(&bytes).is_ok())
}

fn decision_name(decision: Decision) -> &'static str {
    match decision {
        Decision::Allow => "allow",
        Decision::Deny => "deny",
        Decision::Timeout => "timeout",
        Decision::Unavailable => "unavailable",
    }
}

async fn read_line(stream: impl AsyncRead + Unpin) -> Option<String> {
    let mut line = String::new();
    BufReader::new(stream.take(MAX_LINE))
        .read_line(&mut line)
        .await
        .ok()?;
    line.ends_with('\n').then_some(line)
}

async fn write_line(stream: &mut (impl AsyncWrite + Unpin), value: &impl Serialize) -> Option<()> {
    let mut line = serde_json::to_vec(value).ok()?;
    line.push(b'\n');
    stream.write_all(&line).await.ok()?;
    stream.flush().await.ok()
}

/// One client, from its request to the answer.
async fn serve_client<S>(
    stream: S,
    secret: &str,
    approvals: &Approvals,
    frontend: &dyn Frontend,
    time: Duration,
) -> Option<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut read, mut write) = tokio::io::split(stream);
    let line = tokio::time::timeout(Duration::from_secs(5), read_line(&mut read))
        .await
        .ok()??;
    let ask: Ask = serde_json::from_str(&line).ok()?;
    if !signed(secret, &["ask", &ask.nonce, &ask.request], &ask.mac) {
        return None;
    }
    let request: Request = serde_json::from_str(&ask.request).ok()?;
    let mut spare = [0u8; 1];
    let decision = tokio::select! {
        decision = approvals.decide(request, frontend, time) => decision,
        // The client gave up, or said more than it should: the request is withdrawn.
        _ = read.read(&mut spare) => return None,
    };
    let name = decision_name(decision);
    let answer = Answer {
        decision,
        mac: sign(secret, &["answer", &ask.nonce, &ask.request, name]),
    };
    write_line(&mut write, &answer).await
}

async fn talk<S>(mut stream: S, secret: &str, request: &Request) -> Option<Decision>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let nonce = random_secret();
    let request = serde_json::to_string(request).ok()?;
    let ask = Ask {
        mac: sign(secret, &["ask", &nonce, &request]),
        nonce: nonce.clone(),
        request: request.clone(),
    };
    write_line(&mut stream, &ask).await?;
    let answer: Answer = serde_json::from_str(&read_line(&mut stream).await?).ok()?;
    let name = decision_name(answer.decision);
    signed(secret, &["answer", &nonce, &request, name], &answer.mac).then_some(answer.decision)
}

/// Asks the app running from the folder `dir`.
pub async fn ask(dir: &Path, request: &Request) -> Decision {
    ask_within(dir, request, ANSWER_TIME + Duration::from_secs(5)).await
}

async fn ask_within(dir: &Path, request: &Request, time: Duration) -> Decision {
    let asked = async {
        let key: Key = serde_json::from_slice(&std::fs::read(dir.join(KEY_FILE)).ok()?).ok()?;
        let stream = transport::connect(&key.address).await?;
        talk(stream, &key.secret, request).await
    };
    tokio::time::timeout(time, asked)
        .await
        .ok()
        .flatten()
        .unwrap_or(Decision::Unavailable)
}

/// Listens for requests until the app ends. A second copy of the app leaves the
/// first one listening.
pub async fn serve(
    dir: PathBuf,
    approvals: Arc<Approvals>,
    frontend: Arc<dyn Frontend>,
) -> std::io::Result<()> {
    serve_for(dir, approvals, frontend, ANSWER_TIME).await
}

async fn serve_for(
    dir: PathBuf,
    approvals: Arc<Approvals>,
    frontend: Arc<dyn Frontend>,
    time: Duration,
) -> std::io::Result<()> {
    let previous: Option<Key> = std::fs::read(dir.join(KEY_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if let Some(previous) = &previous
        && transport::connect(&previous.address).await.is_some()
    {
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    let mut listener = transport::Listener::bind(&dir)?;
    let key = Key {
        secret: random_secret(),
        address: listener.address(),
    };
    write_private(
        &dir.join(KEY_FILE),
        &serde_json::to_vec(&key).map_err(std::io::Error::other)?,
    )?;
    let secret: Arc<str> = key.secret.into();
    loop {
        let stream = listener.accept().await?;
        let (secret, approvals, frontend) = (secret.clone(), approvals.clone(), frontend.clone());
        tokio::spawn(async move {
            serve_client(stream, &secret, &approvals, &*frontend, time).await;
        });
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let temporary = path.with_extension("tmp");
    let _ = std::fs::remove_file(&temporary);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&temporary)?.write_all(bytes)?;
    std::fs::rename(temporary, path)
}

#[cfg(unix)]
mod transport {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use tokio::net::{UnixListener, UnixStream};

    /// The longest path a socket takes on macOS; Linux takes a few more.
    const MAX_PATH: usize = 103;

    pub struct Listener {
        listener: UnixListener,
        path: PathBuf,
    }

    impl Listener {
        pub fn bind(dir: &Path) -> std::io::Result<Self> {
            let mut path = dir.join("mcp.sock");
            if path.as_os_str().len() > MAX_PATH {
                // A folder of its own that only the user can enter.
                let folder =
                    std::env::temp_dir().join(format!("teiu-{}", uuid::Uuid::new_v4().simple()));
                std::fs::create_dir(&folder)?;
                std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))?;
                path = folder.join("mcp.sock");
            }
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            let listener = UnixListener::bind(&path)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            Ok(Self { listener, path })
        }

        pub fn address(&self) -> String {
            self.path.to_string_lossy().into_owned()
        }

        pub async fn accept(&mut self) -> std::io::Result<UnixStream> {
            Ok(self.listener.accept().await?.0)
        }
    }

    pub async fn connect(address: &str) -> Option<UnixStream> {
        UnixStream::connect(address).await.ok()
    }
}

#[cfg(windows)]
mod transport {
    use std::path::Path;

    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

    /// One instance of the pipe, which only its owner and the system can open.
    fn instance(name: &str, first: bool) -> std::io::Result<NamedPipeServer> {
        let sddl: Vec<u16> = "D:P(A;;GA;;;OW)(A;;GA;;;SY)\0".encode_utf16().collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: the text ends in a zero, and the descriptor is freed below.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if converted == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        // SAFETY: the attributes and their descriptor live until the call returns.
        let pipe = unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    name,
                    (&raw mut attributes).cast::<std::ffi::c_void>(),
                )
        };
        // SAFETY: allocated by the conversion above.
        unsafe { LocalFree(descriptor) };
        pipe
    }

    pub struct Listener {
        name: String,
        next: NamedPipeServer,
    }

    impl Listener {
        pub fn bind(_: &Path) -> std::io::Result<Self> {
            // A name nobody can guess, so it cannot be taken beforehand.
            let name = format!(
                r"\\.\pipe\teiu-studio-mcp-{}",
                uuid::Uuid::new_v4().simple()
            );
            let next = instance(&name, true)?;
            Ok(Self { name, next })
        }

        pub fn address(&self) -> String {
            self.name.clone()
        }

        pub async fn accept(&mut self) -> std::io::Result<NamedPipeServer> {
            self.next.connect().await?;
            let following = instance(&self.name, false)?;
            Ok(std::mem::replace(&mut self.next, following))
        }
    }

    pub async fn connect(address: &str) -> Option<NamedPipeClient> {
        // Not a pipe of another computer.
        if !address.starts_with(r"\\.\pipe\") {
            return None;
        }
        ClientOptions::new().open(address).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window that answers every request with `answer`, or not at all.
    struct Window {
        approvals: Arc<Approvals>,
        visible: bool,
        answer: Option<bool>,
        asked: Mutex<Vec<String>>,
    }

    impl Frontend for Window {
        fn visible(&self) -> bool {
            self.visible
        }

        fn ask(&self, approval: &Approval) {
            self.asked
                .lock()
                .unwrap()
                .push(approval.request.statement.clone());
            if let Some(answer) = self.answer {
                let (approvals, id) = (self.approvals.clone(), approval.id.clone());
                tokio::spawn(async move { approvals.answer(&id, answer) });
            }
        }

        fn closed(&self, _: &str) {}
    }

    fn request() -> Request {
        Request {
            assistant: "Claude".into(),
            connection: "shop".into(),
            database: "shop_dev".into(),
            engine: Engine::Postgres,
            environment: Environment::Development,
            tool: "run_read".into(),
            statement: "SELECT 1".into(),
            rows: None,
        }
    }

    struct App {
        dir: PathBuf,
        window: Arc<Window>,
        server: tokio::task::JoinHandle<()>,
    }

    impl Drop for App {
        fn drop(&mut self) {
            self.server.abort();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    async fn app(answer: Option<bool>, visible: bool, ready: bool) -> App {
        let dir = std::env::temp_dir().join(format!("tb-{}", uuid::Uuid::new_v4().simple()));
        let approvals = Arc::new(Approvals::default());
        approvals.set_ready(ready);
        let window = Arc::new(Window {
            approvals: approvals.clone(),
            visible,
            answer,
            asked: Default::default(),
        });
        let serving = serve_for(
            dir.clone(),
            approvals,
            window.clone(),
            Duration::from_millis(300),
        );
        let server = tokio::spawn(async move {
            serving.await.unwrap();
        });
        while !dir.join(KEY_FILE).exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        App {
            dir,
            window,
            server,
        }
    }

    #[tokio::test]
    async fn allows_what_the_user_allows() {
        // Arrange
        let app = app(Some(true), true, true).await;

        // Act
        let decision = ask(&app.dir, &request()).await;

        // Assert
        assert_eq!(decision, Decision::Allow);
    }

    #[tokio::test]
    async fn denies_what_the_user_denies() {
        // Arrange
        let app = app(Some(false), true, true).await;

        // Act
        let decision = ask(&app.dir, &request()).await;

        // Assert
        assert_eq!(decision, Decision::Deny);
    }

    #[tokio::test]
    async fn times_out_without_an_answer() {
        // Arrange
        let app = app(None, true, true).await;

        // Act
        let decision = ask(&app.dir, &request()).await;

        // Assert
        assert_eq!(decision, Decision::Timeout);
    }

    #[tokio::test]
    async fn shows_the_user_the_statement_that_was_asked() {
        // Arrange
        let app = app(Some(true), true, true).await;

        // Act
        ask(&app.dir, &request()).await;

        // Assert
        assert_eq!(*app.window.asked.lock().unwrap(), ["SELECT 1"]);
    }

    #[tokio::test]
    async fn asks_nothing_while_the_window_is_hidden() {
        // Arrange
        let app = app(Some(true), false, true).await;

        // Act
        let decision = ask(&app.dir, &request()).await;

        // Assert
        assert_eq!(decision, Decision::Unavailable);
    }

    #[tokio::test]
    async fn asks_nothing_while_no_dialog_listens() {
        // Arrange
        let app = app(Some(true), true, false).await;

        // Act
        let decision = ask(&app.dir, &request()).await;

        // Assert
        assert_eq!(decision, Decision::Unavailable);
    }

    #[tokio::test]
    async fn is_unavailable_when_the_app_is_not_running() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("tb-{}", uuid::Uuid::new_v4().simple()));

        // Act
        let decision = ask(&dir, &request()).await;

        // Assert
        assert_eq!(decision, Decision::Unavailable);
    }

    #[tokio::test]
    async fn refuses_a_request_signed_with_another_secret() {
        // Arrange
        let app = app(Some(true), true, true).await;
        let file = app.dir.join(KEY_FILE);
        let mut key: Key = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        key.secret = random_secret();
        std::fs::write(&file, serde_json::to_vec(&key).unwrap()).unwrap();

        // Act
        let decision = ask(&app.dir, &request()).await;

        // Assert
        assert_eq!(decision, Decision::Unavailable);
    }

    #[tokio::test]
    async fn refuses_an_answer_that_is_not_signed() {
        // Arrange
        let (client, mut fake) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            read_line(&mut fake).await;
            let answer = Answer {
                decision: Decision::Allow,
                mac: "00".repeat(32),
            };
            write_line(&mut fake, &answer).await;
        });

        // Act
        let decision = talk(client, "secret", &request()).await;

        // Assert
        assert_eq!(decision, None);
    }

    #[tokio::test]
    async fn refuses_an_answer_signed_for_another_statement() {
        // Arrange
        let (client, mut fake) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            let ask: Ask = serde_json::from_str(&read_line(&mut fake).await.unwrap()).unwrap();
            let other = ask.request.replace("SELECT 1", "SELECT 2");
            let answer = Answer {
                decision: Decision::Allow,
                mac: sign("secret", &["answer", &ask.nonce, &other, "allow"]),
            };
            write_line(&mut fake, &answer).await;
        });

        // Act
        let decision = talk(client, "secret", &request()).await;

        // Assert
        assert_eq!(decision, None);
    }

    #[tokio::test]
    async fn answers_a_request_only_once() {
        // Arrange
        let app = app(Some(false), true, true).await;
        ask(&app.dir, &request()).await;

        // Act
        let answered = app.window.approvals.answer("gone", true);

        // Assert
        assert!(!answered);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn keeps_the_secret_readable_by_the_user_alone() {
        use std::os::unix::fs::PermissionsExt;
        // Arrange
        let app = app(None, true, true).await;

        // Act
        let mode = std::fs::metadata(app.dir.join(KEY_FILE))
            .unwrap()
            .permissions()
            .mode();

        // Assert
        assert_eq!(mode & 0o777, 0o600);
    }
}
