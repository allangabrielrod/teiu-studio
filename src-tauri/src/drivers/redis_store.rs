//! The Redis session.
//!
//! Nothing here takes a command from the interface: it offers the operations of
//! the keys screen, and every command goes through `redis_gate`. A read-only
//! session is one the gate lets no write out of. Keys are looked for with `SCAN`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use redis::aio::MultiplexedConnection;
use redis::{AsyncConnectionConfig, Cmd, FromRedisValue, Pipeline, RedisConnectionInfo};
use rustls_platform_verifier::BuilderVerifierExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, watch};
use tokio::task::AbortHandle;

use super::keys::{KeyDetails, KeyInfo, KeyPage, KeyStore, KeyValue, SaveOutcome};
use super::{
    Change, ColumnDefinition, DbError, Engine, ErrorKind, EventSink, Node, NodeRef, Profile,
    Result, RowSink, SchemaDiagram, ScriptSink, Session, SslMode, StatsSnapshot, TableColumns,
    TableData, TableRef, TableStructure, redis_gate,
};
use crate::import::{ImportData, Imported};
use crate::ssh::{Forward, SshAccess, Tunnel};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
/// How many keys one page of the keys screen aims for.
const PAGE: usize = 100;
/// How much each `SCAN` is asked to look at, and how many make one page at most.
const SCAN_COUNT: usize = 500;
const SCAN_ROUNDS: usize = 100;
/// How many keys the tree reads to find the prefixes of a database.
const TREE_KEYS: usize = 10_000;
/// How many keys the tree shows under one prefix.
const PREFIX_KEYS: usize = 500;
/// Most elements and bytes of a value that are read. A longer one is not edited.
const MAX_ELEMENTS: usize = 1000;
const MAX_BYTES: usize = 1 << 20;

/// Writes a key or value as text that [`unescape`] reads back.
fn escape(bytes: &[u8]) -> String {
    let mut text = String::new();
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '\\' {
                text.push('\\');
            }
            text.push(c);
        }
        for byte in chunk.invalid() {
            text.push_str(&format!("\\x{byte:02x}"));
        }
    }
    text
}

fn unescape(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    loop {
        match rest {
            [] => return bytes,
            [b'\\', b'\\', tail @ ..] => {
                bytes.push(b'\\');
                rest = tail;
            }
            [b'\\', b'x', high, low, tail @ ..]
                if high.is_ascii_hexdigit() && low.is_ascii_hexdigit() =>
            {
                let digit = |d: u8| (d as char).to_digit(16).unwrap_or_default() as u8;
                bytes.push(digit(*high) * 16 + digit(*low));
                rest = tail;
            }
            [first, tail @ ..] => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
}

/// A `MATCH` pattern for the keys that start with `prefix`, read literally.
fn starting_with(prefix: &[u8]) -> Vec<u8> {
    let mut pattern = Vec::new();
    for &byte in prefix {
        if b"*?[]\\".contains(&byte) {
            pattern.push(b'\\');
        }
        pattern.push(byte);
    }
    pattern.push(b'*');
    pattern
}

fn command(name: &str) -> Cmd {
    redis::cmd(name)
}

fn keyed(name: &str, key: &[u8]) -> Cmd {
    let mut cmd = command(name);
    cmd.arg(key);
    cmd
}

fn words(cmd: &Cmd) -> Vec<&[u8]> {
    cmd.args_iter()
        .map(|arg| match arg {
            redis::Arg::Simple(bytes) => bytes,
            _ => b"0",
        })
        .collect()
}

/// Turns a driver error into the app's error, without the password even if a
/// server were to repeat it.
fn db_error(error: redis::RedisError, password: &str) -> DbError {
    let kind = if error.is_io_error() {
        ErrorKind::Connection
    } else {
        ErrorKind::Other
    };
    let mut message = error.to_string();
    if !password.is_empty() {
        message = message.replace(password, "***");
    }
    DbError::new(kind, message)
}

/// Everything needed to open one more connection.
struct Server {
    profile: Profile,
    password: String,
    /// Carries every connection to the server, and closes with the session.
    tunnel: Option<Tunnel>,
}

/// One connection, on one database.
struct Link {
    conn: MultiplexedConnection,
    driver: AbortHandle,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

async fn handshake<S>(info: &RedisConnectionInfo, stream: S) -> redis::RedisResult<Link>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let config = AsyncConnectionConfig::new().set_response_timeout(Some(RESPONSE_TIMEOUT));
    let (conn, driver) = MultiplexedConnection::new_with_config(info, stream, config).await?;
    Ok(Link {
        conn,
        driver: tokio::spawn(driver).abort_handle(),
    })
}

impl Server {
    /// Opens a connection on database `db`. With TLS, the certificate is checked
    /// against the system's authorities and the profile's host name.
    async fn open(&self, db: i64) -> Result<Link> {
        let profile = &self.profile;
        let mut info = RedisConnectionInfo::default().set_db(db);
        if !profile.user.is_empty() {
            info = info.set_username(&profile.user);
        }
        if !self.password.is_empty() {
            info = info.set_password(&self.password);
        }
        let attempt = async {
            match &self.tunnel {
                Some(tunnel) => {
                    let stream = tunnel.stream(&profile.host, profile.port).await?;
                    self.secured(&info, stream).await
                }
                None => {
                    let stream = TcpStream::connect((profile.host.as_str(), profile.port))
                        .await
                        .map_err(|e| DbError::new(ErrorKind::Connection, e.to_string()))?;
                    self.secured(&info, stream).await
                }
            }
        };
        let result = tokio::time::timeout(CONNECT_TIMEOUT, attempt)
            .await
            .unwrap_or_else(|_| {
                Err(DbError::new(
                    ErrorKind::Connection,
                    "The server did not answer in time",
                ))
            });
        result.map_err(|mut error| {
            if error.kind != ErrorKind::Ssh {
                error.kind = ErrorKind::Connection;
                let text = error.message.to_ascii_lowercase();
                let hint = if text.contains("auth") || text.contains("wrongpass") {
                    "Check the user and the password."
                } else if text.contains("db index") {
                    "Check the database number."
                } else {
                    "Check the server, the port and the TLS option."
                };
                error.hint = Some(hint.to_owned());
            }
            error
        })
    }

    async fn secured<S>(&self, info: &RedisConnectionInfo, stream: S) -> Result<Link>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let failed = |e| db_error(e, &self.password);
        if self.profile.ssl == SslMode::Off {
            return handshake(info, stream).await.map_err(failed);
        }
        let tls = |e: rustls::Error| DbError::new(ErrorKind::Connection, e.to_string());
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(tls)?
            .with_platform_verifier()
            .map_err(tls)?
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(self.profile.host.clone())
            .map_err(|e| DbError::new(ErrorKind::Connection, e.to_string()))?;
        let secure = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(name, stream)
            .await
            .map_err(|e| DbError::new(ErrorKind::Connection, e.to_string()))?;
        handshake(info, secure).await.map_err(failed)
    }
}

pub struct RedisSession {
    server: Server,
    db: i64,
    /// The database the session is on. Every write goes through it, one at a time.
    main: Mutex<Link>,
    /// Connections that the tree opened on other databases.
    others: Mutex<HashMap<i64, Link>>,
    writable: AtomicBool,
}

/// What an edit changes.
#[derive(Debug, Default)]
struct Edit {
    commands: Vec<Cmd>,
    /// How many elements it drops.
    removed: usize,
    /// The key is rebuilt, so its expiry is set again.
    rebuilt: bool,
}

fn twice(names: &[&str]) -> bool {
    let mut seen = HashSet::new();
    !names.iter().all(|name| seen.insert(name))
}

/// The commands that turn `old` into `new`. Additions go first, so the key is
/// never left empty on the way, which would delete it and its expiry.
fn edit(key: &[u8], old: &KeyValue, new: &KeyValue) -> Result<Edit> {
    let mut plan = Edit::default();
    let empty = || DbError::other("A key cannot be left empty. Delete it instead.");
    let repeated = || DbError::other("A field or member is written twice");
    match (old, new) {
        (KeyValue::String { value: before }, KeyValue::String { value }) => {
            if before != value {
                let mut set = keyed("SET", key);
                set.arg(value).arg("KEEPTTL");
                plan.commands.push(set);
            }
        }
        (KeyValue::Hash { fields: before }, KeyValue::Hash { fields }) => {
            if fields.is_empty() {
                return Err(empty());
            }
            if twice(&fields.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>()) {
                return Err(repeated());
            }
            let before: BTreeMap<_, _> = before.iter().cloned().collect();
            let after: BTreeMap<_, _> = fields.iter().cloned().collect();
            let changed: Vec<_> = fields
                .iter()
                .filter(|(f, v)| before.get(f) != Some(v))
                .collect();
            if !changed.is_empty() {
                let mut set = keyed("HSET", key);
                for (field, value) in changed {
                    set.arg(field).arg(value);
                }
                plan.commands.push(set);
            }
            let gone: Vec<_> = before.keys().filter(|f| !after.contains_key(*f)).collect();
            if !gone.is_empty() {
                plan.removed = gone.len();
                let mut delete = keyed("HDEL", key);
                delete.arg(gone);
                plan.commands.push(delete);
            }
        }
        (KeyValue::Set { members: before }, KeyValue::Set { members }) => {
            if members.is_empty() {
                return Err(empty());
            }
            if twice(&members.iter().map(String::as_str).collect::<Vec<_>>()) {
                return Err(repeated());
            }
            let before: BTreeSet<_> = before.iter().collect();
            let after: BTreeSet<_> = members.iter().collect();
            let added: Vec<_> = after.difference(&before).collect();
            if !added.is_empty() {
                let mut add = keyed("SADD", key);
                add.arg(added);
                plan.commands.push(add);
            }
            let gone: Vec<_> = before.difference(&after).collect();
            if !gone.is_empty() {
                plan.removed = gone.len();
                let mut remove = keyed("SREM", key);
                remove.arg(gone);
                plan.commands.push(remove);
            }
        }
        (KeyValue::Zset { members: before }, KeyValue::Zset { members }) => {
            if members.is_empty() {
                return Err(empty());
            }
            if twice(&members.iter().map(|(m, _)| m.as_str()).collect::<Vec<_>>()) {
                return Err(repeated());
            }
            if let Some((_, score)) = members
                .iter()
                .find(|(_, s)| s.parse::<f64>().map_or(true, f64::is_nan))
            {
                return Err(DbError::other("{0} is not a score").arg(score));
            }
            let before: BTreeMap<_, _> = before.iter().cloned().collect();
            let after: BTreeMap<_, _> = members.iter().cloned().collect();
            let changed: Vec<_> = members
                .iter()
                .filter(|(m, s)| before.get(m) != Some(s))
                .collect();
            if !changed.is_empty() {
                let mut add = keyed("ZADD", key);
                for (member, score) in changed {
                    add.arg(score).arg(member);
                }
                plan.commands.push(add);
            }
            let gone: Vec<_> = before.keys().filter(|m| !after.contains_key(*m)).collect();
            if !gone.is_empty() {
                plan.removed = gone.len();
                let mut remove = keyed("ZREM", key);
                remove.arg(gone);
                plan.commands.push(remove);
            }
        }
        (KeyValue::List { items: before }, KeyValue::List { items }) => {
            if items.is_empty() {
                return Err(empty());
            }
            let push = |values: &[String]| {
                let mut push = keyed("RPUSH", key);
                push.arg(values);
                push
            };
            if items.len() < before.len() {
                // Redis cannot remove by position: the list is written again.
                plan.removed = before.len() - items.len();
                plan.rebuilt = true;
                plan.commands.push(keyed("DEL", key));
                plan.commands.push(push(items));
            } else {
                for (index, (item, was)) in items.iter().zip(before).enumerate() {
                    if item != was {
                        let mut set = keyed("LSET", key);
                        set.arg(index).arg(item);
                        plan.commands.push(set);
                    }
                }
                if items.len() > before.len() {
                    plan.commands.push(push(&items[before.len()..]));
                }
            }
        }
        _ => return Err(DbError::other("The type of a key cannot be changed")),
    }
    Ok(plan)
}

/// The same value, however the server ordered what has no order.
fn same(a: &KeyValue, b: &KeyValue) -> bool {
    let sorted = |value: &KeyValue| {
        let mut value = value.clone();
        match &mut value {
            KeyValue::Hash { fields } => fields.sort(),
            KeyValue::Set { members } => members.sort(),
            KeyValue::Zset { members } => members.sort(),
            KeyValue::String { .. } | KeyValue::List { .. } | KeyValue::Other => {}
        }
        value
    };
    sorted(a) == sorted(b)
}

/// Collects elements until there are too many to show.
#[derive(Default)]
struct Reading {
    bytes: usize,
    truncated: bool,
    binary: bool,
}

impl Reading {
    fn text(&mut self, bytes: &[u8]) -> String {
        let room = MAX_BYTES.saturating_sub(self.bytes);
        let mut kept = &bytes[..bytes.len().min(room)];
        if kept.len() < bytes.len() {
            self.truncated = true;
            // A cut in the middle of a character does not make the value binary.
            if let Err(error) = std::str::from_utf8(kept)
                && error.error_len().is_none()
            {
                kept = &kept[..error.valid_up_to()];
            }
        }
        self.bytes += kept.len();
        match std::str::from_utf8(kept) {
            Ok(text) => text.to_owned(),
            Err(_) => {
                self.binary = true;
                escape(kept)
            }
        }
    }
}

impl RedisSession {
    pub async fn connect(profile: Profile, password: String) -> Result<Self> {
        Self::connect_with(profile, password, &SshAccess::default()).await
    }

    pub async fn connect_with(profile: Profile, password: String, ssh: &SshAccess) -> Result<Self> {
        let db = match profile.database.trim() {
            "" => 0,
            number => number
                .strip_prefix("db")
                .unwrap_or(number)
                .parse::<u16>()
                .map_err(|_| DbError::other("The database must be a number, such as 0"))?
                .into(),
        };
        let tunnel = match &profile.ssh {
            Some(settings) => Some(Tunnel::open(settings, ssh).await?),
            None => None,
        };
        let writable = !profile.opens_read_only();
        let server = Server {
            profile,
            password,
            tunnel,
        };
        let main = server.open(db).await?;
        let session = Self {
            server,
            db,
            main: Mutex::new(main),
            others: Default::default(),
            writable: AtomicBool::new(writable),
        };
        // A user that may not read the server's information is let through.
        let mode = session.info("server", "redis_mode").await;
        if matches!(mode.as_deref(), Some("cluster" | "sentinel")) {
            return Err(DbError::other(
                "Redis Cluster and Sentinel are not supported yet",
            ));
        }
        Ok(session)
    }

    /// The only way a command leaves the session.
    async fn query<T: FromRedisValue>(&self, link: &mut Link, cmd: &Cmd) -> Result<T> {
        redis_gate::check(&words(cmd), self.writable())?;
        cmd.query_async(&mut link.conn)
            .await
            .map_err(|e| db_error(e, &self.server.password))
    }

    /// As [`Self::query`], for commands sent together.
    async fn pipeline<T: FromRedisValue>(&self, link: &mut Link, pipe: &Pipeline) -> Result<T> {
        for cmd in pipe.cmd_iter() {
            redis_gate::check(&words(cmd), self.writable())?;
        }
        pipe.query_async(&mut link.conn)
            .await
            .map_err(|e| db_error(e, &self.server.password))
    }

    async fn info(&self, section: &str, name: &str) -> Option<String> {
        let mut link = self.main.lock().await;
        let mut cmd = command("INFO");
        cmd.arg(section);
        let text: String = self.query(&mut link, &cmd).await.ok()?;
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .map(|value| value.trim().to_owned())
    }

    fn require_writable(&self) -> Result<()> {
        if self.writable() {
            return Ok(());
        }
        Err(DbError::new(
            ErrorKind::ReadOnly,
            "This connection is read-only",
        ))
    }

    /// One step of `SCAN`.
    async fn scan_step(
        &self,
        link: &mut Link,
        cursor: u64,
        pattern: &[u8],
    ) -> Result<(u64, Vec<Vec<u8>>)> {
        let mut cmd = command("SCAN");
        cmd.arg(cursor)
            .arg("MATCH")
            .arg(pattern)
            .arg("COUNT")
            .arg(SCAN_COUNT);
        self.query(link, &cmd).await
    }

    /// Keys that match, up to about `limit`, and the cursor left over.
    async fn matching(
        &self,
        link: &mut Link,
        pattern: &[u8],
        mut cursor: u64,
        limit: usize,
        rounds: usize,
    ) -> Result<(Vec<Vec<u8>>, u64)> {
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        for _ in 0..rounds {
            let (next, found) = self.scan_step(link, cursor, pattern).await?;
            cursor = next;
            // SCAN may return a key twice.
            keys.extend(found.into_iter().filter(|key| seen.insert(key.clone())));
            if cursor == 0 || keys.len() >= limit {
                break;
            }
        }
        Ok((keys, cursor))
    }

    async fn details(&self, link: &mut Link, key: &str) -> Result<KeyDetails> {
        let raw = unescape(key);
        let gone = || DbError::other("The key no longer exists");
        let kind: String = self.query(link, &keyed("TYPE", &raw)).await?;
        if kind == "none" {
            return Err(gone());
        }
        let left: i64 = self.query(link, &keyed("PTTL", &raw)).await?;
        if left == -2 {
            return Err(gone());
        }
        let mut reading = Reading::default();
        let value = match kind.as_str() {
            "string" => {
                let length: usize = self.query(link, &keyed("STRLEN", &raw)).await?;
                let mut get = keyed("GETRANGE", &raw);
                get.arg(0).arg(MAX_BYTES - 1);
                let bytes: Vec<u8> = self.query(link, &get).await?;
                let value = reading.text(&bytes);
                reading.truncated |= length > bytes.len();
                KeyValue::String { value }
            }
            "hash" => KeyValue::Hash {
                fields: self.pairs(link, "HSCAN", &raw, &mut reading).await?,
            },
            "set" => {
                let mut members = Vec::new();
                let mut seen = HashSet::new();
                let mut cursor = 0u64;
                loop {
                    let mut scan = keyed("SSCAN", &raw);
                    scan.arg(cursor).arg("COUNT").arg(SCAN_COUNT);
                    let (next, batch): (u64, Vec<Vec<u8>>) = self.query(link, &scan).await?;
                    cursor = next;
                    for member in batch {
                        if members.len() >= MAX_ELEMENTS || reading.truncated {
                            reading.truncated = true;
                        } else if seen.insert(member.clone()) {
                            members.push(reading.text(&member));
                        }
                    }
                    if cursor == 0 || reading.truncated {
                        break;
                    }
                }
                reading.truncated |= cursor != 0;
                KeyValue::Set { members }
            }
            "list" => {
                let length: usize = self.query(link, &keyed("LLEN", &raw)).await?;
                let mut range = keyed("LRANGE", &raw);
                range.arg(0).arg(MAX_ELEMENTS - 1);
                let batch: Vec<Vec<u8>> = self.query(link, &range).await?;
                reading.truncated = length > batch.len();
                let items = batch.iter().map(|item| reading.text(item)).collect();
                KeyValue::List { items }
            }
            "zset" => {
                let count: usize = self.query(link, &keyed("ZCARD", &raw)).await?;
                let mut range = keyed("ZREVRANGE", &raw);
                range.arg(0).arg(MAX_ELEMENTS - 1).arg("WITHSCORES");
                let batch: Vec<Vec<u8>> = self.query(link, &range).await?;
                reading.truncated = count > batch.len() / 2;
                let members = batch
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| (reading.text(&pair[0]), escape(&pair[1])))
                    .collect();
                KeyValue::Zset { members }
            }
            _ => KeyValue::Other,
        };
        Ok(KeyDetails {
            key: key.to_owned(),
            kind,
            // Rounded up, so a key about to go does not read as gone.
            ttl: u64::try_from(left).ok().map(|ms| ms.div_ceil(1000)),
            value,
            truncated: reading.truncated,
            binary: reading.binary,
        })
    }

    async fn pairs(
        &self,
        link: &mut Link,
        name: &str,
        key: &[u8],
        reading: &mut Reading,
    ) -> Result<Vec<(String, String)>> {
        let mut pairs = Vec::new();
        let mut seen = HashSet::new();
        let mut cursor = 0u64;
        loop {
            let mut scan = keyed(name, key);
            scan.arg(cursor).arg("COUNT").arg(SCAN_COUNT);
            let (next, batch): (u64, Vec<Vec<u8>>) = self.query(link, &scan).await?;
            cursor = next;
            for pair in batch.as_chunks::<2>().0 {
                if pairs.len() >= MAX_ELEMENTS || reading.truncated {
                    reading.truncated = true;
                } else if seen.insert(pair[0].clone()) {
                    pairs.push((reading.text(&pair[0]), reading.text(&pair[1])));
                }
            }
            if cursor == 0 || reading.truncated {
                break;
            }
        }
        reading.truncated |= cursor != 0;
        Ok(pairs)
    }

    /// Writes while the key is watched: nothing is written if it changes meanwhile.
    async fn write(
        &self,
        link: &mut Link,
        key: &str,
        old: &KeyValue,
        new: &KeyValue,
        confirmed: bool,
    ) -> Result<SaveOutcome> {
        let changed = || DbError::other("The key changed since it was read. Nothing was written.");
        let raw = unescape(key);
        self.query::<()>(link, &keyed("WATCH", &raw)).await?;
        let current = self.details(link, key).await?;
        if current.truncated || current.binary {
            return Err(DbError::other(
                "A value that is too long or is not text cannot be edited",
            ));
        }
        if !same(&current.value, old) {
            return Err(changed());
        }
        let plan = edit(&raw, &current.value, new)?;
        if plan.removed > 0 && !confirmed {
            return Ok(SaveOutcome::NeedsConfirmation {
                removed: plan.removed,
            });
        }
        if plan.commands.is_empty() {
            return Ok(SaveOutcome::Done);
        }
        let mut pipe = redis::pipe();
        pipe.atomic();
        for cmd in &plan.commands {
            pipe.add_command(cmd.clone());
        }
        if plan.rebuilt {
            let left: i64 = self.query(link, &keyed("PTTL", &raw)).await?;
            if left > 0 {
                let mut expire = keyed("PEXPIRE", &raw);
                expire.arg(left);
                pipe.add_command(expire);
            }
        }
        // `EXEC` answers nothing when the watched key changed.
        let done: Option<Vec<redis::Value>> = self.pipeline(link, &pipe).await?;
        done.map(|_| SaveOutcome::Done).ok_or_else(changed)
    }

    /// The databases of the server, or those in use if it does not say how many.
    async fn databases(&self) -> Result<Vec<i64>> {
        let mut cmd = command("CONFIG");
        cmd.arg("GET").arg("databases");
        let mut link = self.main.lock().await;
        let count: Result<HashMap<String, i64>> = self.query(&mut link, &cmd).await;
        if let Some(&count) = count.ok().as_ref().and_then(|map| map.get("databases")) {
            return Ok((0..count.min(1024)).collect());
        }
        let mut info = command("INFO");
        info.arg("keyspace");
        let text: String = self.query(&mut link, &info).await.unwrap_or_default();
        let mut used: BTreeSet<i64> = text
            .lines()
            .filter_map(|line| line.strip_prefix("db")?.split(':').next()?.parse().ok())
            .collect();
        used.extend([0, self.db]);
        Ok(used.into_iter().collect())
    }

    /// Keys of a database for the tree, on a connection to it.
    async fn tree_keys(
        &self,
        db: i64,
        pattern: &[u8],
        limit: usize,
    ) -> Result<(Vec<Vec<u8>>, bool)> {
        let rounds = TREE_KEYS / SCAN_COUNT * 2;
        let found = if db == self.db {
            let mut link = self.main.lock().await;
            self.matching(&mut link, pattern, 0, limit, rounds).await
        } else {
            let mut others = self.others.lock().await;
            let link = match others.entry(db) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(self.server.open(db).await?)
                }
            };
            self.matching(link, pattern, 0, limit, rounds).await
        };
        let (keys, cursor) = found?;
        Ok((keys, cursor != 0))
    }
}

fn node(label: String, icon: &'static str, dir: bool, expandable: bool, at: NodeRef) -> Node {
    Node {
        label,
        icon,
        dir,
        expandable,
        node: at,
    }
}

fn at(kind: &str, database: Option<i64>, name: Option<String>) -> NodeRef {
    NodeRef {
        kind: kind.to_owned(),
        database: database.map(|db| db.to_string()),
        schema: None,
        name,
    }
}

fn key_node(db: i64, key: &[u8]) -> Node {
    let key = escape(key);
    let at = at("key", Some(db), Some(key.clone()));
    node(key, "key", false, false, at)
}

/// Says that the tree did not read every key.
fn more_node(db: i64) -> Node {
    let label = "More keys: use the key pattern".to_owned();
    node(label, "key", true, false, at("more", Some(db), None))
}

/// The keys of a database as folders of those that share what comes before a `:`.
fn grouped(db: i64, keys: Vec<Vec<u8>>) -> Vec<Node> {
    let mut prefixes = BTreeSet::new();
    let mut plain = BTreeSet::new();
    for key in keys {
        match key.iter().position(|&byte| byte == b':') {
            Some(colon) => prefixes.insert(key[..=colon].to_vec()),
            None => plain.insert(key),
        };
    }
    let folders = prefixes.into_iter().map(|prefix| {
        let name = escape(&prefix);
        let at = at("prefix", Some(db), Some(name.clone()));
        node(format!("{name}*"), "key", true, true, at)
    });
    folders
        .chain(plain.iter().map(|key| key_node(db, key)))
        .collect()
}

fn unavailable() -> DbError {
    DbError::other("This is not available for {0} yet").arg(Engine::Redis.name())
}

#[async_trait]
impl KeyStore for RedisSession {
    async fn scan(&self, pattern: &str, cursor: Option<&str>) -> Result<KeyPage> {
        let pattern = if pattern.is_empty() { "*" } else { pattern };
        let cursor = cursor.map_or(Ok(0), str::parse).map_err(DbError::other)?;
        let mut link = self.main.lock().await;
        let (keys, next) = self
            .matching(&mut link, pattern.as_bytes(), cursor, PAGE, SCAN_ROUNDS)
            .await?;
        let mut types = redis::pipe();
        for key in &keys {
            types.add_command(keyed("TYPE", key));
        }
        let types: Vec<String> = if keys.is_empty() {
            Vec::new()
        } else {
            self.pipeline(&mut link, &types).await?
        };
        let keys = keys
            .iter()
            .zip(types)
            // One that expired since the scan is left out.
            .filter(|(_, kind)| kind != "none")
            .map(|(key, kind)| KeyInfo {
                key: escape(key),
                kind,
            })
            .collect();
        Ok(KeyPage {
            keys,
            cursor: (next != 0).then(|| next.to_string()),
        })
    }

    async fn read(&self, key: &str) -> Result<KeyDetails> {
        let mut link = self.main.lock().await;
        self.details(&mut link, key).await
    }

    async fn set_expiry(&self, key: &str, seconds: Option<u32>) -> Result<()> {
        self.require_writable()?;
        if seconds == Some(0) {
            return Err(DbError::other("The expiry must be at least 1 second"));
        }
        let raw = unescape(key);
        let mut link = self.main.lock().await;
        let kind: String = self.query(&mut link, &keyed("TYPE", &raw)).await?;
        if kind == "none" {
            return Err(DbError::other("The key no longer exists"));
        }
        let cmd = match seconds {
            Some(seconds) => {
                let mut expire = keyed("EXPIRE", &raw);
                expire.arg(seconds);
                expire
            }
            None => keyed("PERSIST", &raw),
        };
        self.query(&mut link, &cmd).await
    }

    async fn save(
        &self,
        key: &str,
        old: &KeyValue,
        new: &KeyValue,
        confirmed: bool,
    ) -> Result<SaveOutcome> {
        self.require_writable()?;
        let mut link = self.main.lock().await;
        let outcome = self.write(&mut link, key, old, new, confirmed).await;
        // `EXEC` ends the watch; anything else leaves it on the connection.
        let _ = self.query::<()>(&mut link, &command("UNWATCH")).await;
        outcome
    }

    async fn delete(&self, key: &str, confirmed: bool) -> Result<()> {
        self.require_writable()?;
        if !confirmed {
            return Err(DbError::other("Deleting a key needs confirmation"));
        }
        let mut link = self.main.lock().await;
        self.query(&mut link, &keyed("DEL", &unescape(key))).await
    }
}

#[async_trait]
impl Session for RedisSession {
    fn engine(&self) -> Engine {
        Engine::Redis
    }

    fn keys(&self) -> Option<&dyn KeyStore> {
        Some(self)
    }

    async fn children(&self, parent: &NodeRef) -> Result<Vec<Node>> {
        let database = || {
            parent
                .database
                .as_deref()
                .and_then(|db| db.parse::<i64>().ok())
                .ok_or_else(|| DbError::other("Unknown database"))
        };
        Ok(match parent.kind.as_str() {
            "server" => vec![
                node(
                    "Databases".into(),
                    "database",
                    true,
                    true,
                    at("databases", None, None),
                ),
                node(
                    "ACL users".into(),
                    "role",
                    true,
                    true,
                    at("users", None, None),
                ),
            ],
            "databases" => self
                .databases()
                .await?
                .into_iter()
                .map(|db| {
                    let at = at("database", Some(db), None);
                    node(format!("db{db}"), "database", false, true, at)
                })
                .collect(),
            "database" => {
                let db = database()?;
                let (keys, more) = self.tree_keys(db, b"*", TREE_KEYS).await?;
                let mut nodes = grouped(db, keys);
                nodes.extend(more.then(|| more_node(db)));
                nodes
            }
            "prefix" => {
                let db = database()?;
                let prefix = unescape(parent.name.as_deref().unwrap_or_default());
                let (mut keys, more) = self
                    .tree_keys(db, &starting_with(&prefix), PREFIX_KEYS)
                    .await?;
                let more = more || keys.len() > PREFIX_KEYS;
                keys.sort();
                keys.truncate(PREFIX_KEYS);
                let mut nodes: Vec<_> = keys.iter().map(|key| key_node(db, key)).collect();
                nodes.extend(more.then(|| more_node(db)));
                nodes
            }
            "users" => {
                let mut users = command("ACL");
                users.arg("USERS");
                let mut link = self.main.lock().await;
                let users: Vec<String> = self.query(&mut link, &users).await?;
                users
                    .into_iter()
                    .map(|name| {
                        let at = at("user", None, Some(name.clone()));
                        node(name, "role", false, false, at)
                    })
                    .collect()
            }
            _ => Vec::new(),
        })
    }

    async fn execute(&self, _: &str, _: usize, _: EventSink<'_>) -> Result<()> {
        Err(unavailable())
    }

    async fn explain(&self, _: &str, _: ScriptSink<'_>) -> Result<serde_json::Value> {
        Err(unavailable())
    }

    async fn statement_stats(&self) -> Result<StatsSnapshot> {
        Err(unavailable())
    }

    async fn cancel(&self) -> Result<()> {
        Ok(())
    }

    async fn set_writable(&self, writable: bool) -> Result<()> {
        if writable && self.server.profile.read_only {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        self.writable.store(writable, Ordering::SeqCst);
        Ok(())
    }

    async fn set_query_timeout(&self, _: Option<u32>) -> Result<()> {
        Ok(())
    }

    async fn can_close(&self) -> bool {
        self.main.try_lock().is_ok()
    }

    async fn estimate_rows(&self, _: &str) -> Result<Option<i64>> {
        Ok(None)
    }

    async fn completion(&self) -> Result<Vec<TableColumns>> {
        Ok(Vec::new())
    }

    async fn table_rows(&self, _: &TableRef, _: &str, _: usize) -> Result<TableData> {
        Err(unavailable())
    }

    fn change_statements(&self, _: &TableRef, _: &[Change]) -> Result<Vec<String>> {
        Err(unavailable())
    }

    async fn apply_changes(&self, _: &TableRef, _: &[Change], _: ScriptSink<'_>) -> Result<()> {
        Err(unavailable())
    }

    async fn table_structure(&self, _: &TableRef) -> Result<TableStructure> {
        Err(unavailable())
    }

    async fn schema_diagram(&self, _: &str, _: &str) -> Result<SchemaDiagram> {
        Err(unavailable())
    }

    fn add_column_statement(&self, _: &TableRef, _: &ColumnDefinition) -> Result<String> {
        Err(unavailable())
    }

    async fn add_column(
        &self,
        _: &TableRef,
        _: &ColumnDefinition,
        _: ScriptSink<'_>,
    ) -> Result<()> {
        Err(unavailable())
    }

    async fn read_table(
        &self,
        _: &str,
        _: &str,
        _: RowSink<'_>,
        _: watch::Receiver<bool>,
    ) -> Result<()> {
        Err(unavailable())
    }

    async fn import(&self, _: &ImportData, _: watch::Receiver<bool>) -> Result<Imported> {
        Err(unavailable())
    }

    async fn server_version(&self) -> Result<u32> {
        self.info("server", "redis_version")
            .await
            .and_then(|version| version.split('.').next()?.parse().ok())
            .ok_or_else(unavailable)
    }

    fn writable(&self) -> bool {
        self.writable.load(Ordering::SeqCst)
    }

    async fn forward(&self) -> Result<Option<Forward>> {
        Ok(None)
    }

    async fn create_database(&self, _: &str) -> Result<()> {
        Err(unavailable())
    }

    async fn drop_database(&self, _: &str) -> Result<()> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(plan: &Edit) -> Vec<String> {
        plan.commands
            .iter()
            .map(|cmd| {
                let words: Vec<_> = words(cmd)
                    .iter()
                    .map(|w| String::from_utf8_lossy(w).into_owned())
                    .collect();
                words.join(" ")
            })
            .collect()
    }

    fn list(items: &[&str]) -> KeyValue {
        KeyValue::List {
            items: items.iter().map(|i| i.to_string()).collect(),
        }
    }

    fn hash(fields: &[(&str, &str)]) -> KeyValue {
        KeyValue::Hash {
            fields: fields
                .iter()
                .map(|(f, v)| (f.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn reads_back_a_binary_key_it_wrote_as_text() {
        // Arrange
        let key = b"a\\x41\xff\x00:b".as_slice();

        // Act
        let read = unescape(&escape(key));

        // Assert
        assert_eq!(read, key);
    }

    #[test]
    fn reads_a_prefix_literally_in_a_pattern() {
        // Act
        let pattern = starting_with(b"a*[1]:");

        // Assert
        assert_eq!(pattern, b"a\\*\\[1\\]:*");
    }

    #[test]
    fn keeps_the_expiry_of_a_string_it_writes() {
        // Arrange
        let text = |value: &str| KeyValue::String {
            value: value.into(),
        };

        // Act
        let plan = edit(b"k", &text("a"), &text("b")).unwrap();

        // Assert
        assert_eq!(sent(&plan), ["SET k b KEEPTTL"]);
    }

    #[test]
    fn sets_new_fields_before_removing_the_old_ones() {
        // Act
        let plan = edit(b"k", &hash(&[("a", "1")]), &hash(&[("b", "2")])).unwrap();

        // Assert
        assert_eq!(sent(&plan), ["HSET k b 2", "HDEL k a"]);
    }

    #[test]
    fn counts_the_elements_an_edit_drops() {
        // Act
        let plan = edit(b"k", &list(&["a", "b", "c"]), &list(&["a"])).unwrap();

        // Assert
        assert_eq!(plan.removed, 2);
    }

    #[test]
    fn changes_a_list_in_place_when_nothing_is_dropped() {
        // Act
        let plan = edit(b"k", &list(&["a", "b"]), &list(&["a", "B", "c"])).unwrap();

        // Assert
        assert_eq!(sent(&plan), ["LSET k 1 B", "RPUSH k c"]);
    }

    #[test]
    fn refuses_to_leave_a_key_empty() {
        // Act
        let result = edit(b"k", &list(&["a"]), &list(&[]));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_a_field_written_twice() {
        // Act
        let result = edit(b"k", &hash(&[]), &hash(&[("a", "1"), ("a", "2")]));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_a_score_that_is_not_a_number() {
        // Arrange
        let zset = |score: &str| KeyValue::Zset {
            members: vec![("a".into(), score.into())],
        };

        // Act
        let result = edit(b"k", &zset("1"), &zset("high"));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn cuts_a_long_value_between_characters() {
        // Arrange
        let value = "é".repeat(MAX_BYTES);
        let mut reading = Reading::default();

        // Act
        reading.text(&value.as_bytes()[..MAX_BYTES + 1]);

        // Assert
        assert!(!reading.binary);
    }
}
