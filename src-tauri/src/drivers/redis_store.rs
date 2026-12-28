//! The Redis session.
//!
//! Every command goes through `redis_gate`, those typed in the console too. A
//! read-only session is one the gate lets no write out of. Keys are looked for
//! with `SCAN`.
//!
//! With Sentinel, the master it names is what the session talks to. With a
//! cluster, the session keeps a connection to each master and sends a command
//! to the one that holds its key. Both reach the addresses the server
//! announces, through the SSH tunnel when there is one.

use crate::versions::{Release, Version};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use redis::aio::MultiplexedConnection;
use redis::{AsyncConnectionConfig, Cmd, FromRedisValue, Pipeline, RedisConnectionInfo, Value};
use rustls_platform_verifier::BuilderVerifierExt;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, MutexGuard, Notify, watch};
use tokio::task::AbortHandle;

use super::keys::{
    Dump, KeyDetails, KeyInfo, KeyPage, KeyStore, KeyValue, SaveOutcome, SlowCommand, SlowLog,
    StoredKey,
};
use super::{
    Change, ColumnDefinition, DbError, Engine, ErrorKind, EventSink, Node, NodeRef, Profile,
    QueryEvent, RedisMode, Result, RowSink, SchemaDiagram, ScriptSink, Session, SslMode,
    StatsSnapshot, TableColumns, TableData, TableRef, TableStructure, redis_gate,
};
use crate::import::{ImportData, Imported};
use crate::redact;
use crate::redis_script;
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
/// How many elements one command of an export or import carries.
const CHUNK: usize = 1000;
/// How many commands of the slow log of each node are read.
const SLOW_COMMANDS: usize = 128;
const SLOTS: u16 = 16_384;

/// A host and a port.
type Address = (String, u16);

/// The addresses written in a host field: one, or several separated by commas,
/// each with a port of its own or `port`.
fn addresses(hosts: &str, port: u16) -> Result<Vec<Address>> {
    let wrong = || DbError::other("{0} is not a host").arg(hosts);
    let one = |text: &str| -> Result<Address> {
        if let Some(rest) = text.strip_prefix('[') {
            let (host, rest) = rest.split_once(']').ok_or_else(wrong)?;
            let port = match rest.strip_prefix(':') {
                Some(number) => number.parse().map_err(|_| wrong())?,
                None => port,
            };
            return Ok((host.to_owned(), port));
        }
        match text.split_once(':') {
            // More than one `:` is an IPv6 address without a port.
            Some((host, number)) if !number.contains(':') => {
                Ok((host.to_owned(), number.parse().map_err(|_| wrong())?))
            }
            _ => Ok((text.to_owned(), port)),
        }
    };
    let found: Vec<_> = hosts
        .split(',')
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(one)
        .collect::<Result<_>>()?;
    if found.is_empty() {
        return Err(wrong());
    }
    Ok(found)
}

/// The hash slot of a key, or of the part of it between `{` and `}`.
fn slot(key: &[u8]) -> u16 {
    let tagged = key.iter().position(|&b| b == b'{').and_then(|open| {
        let rest = &key[open + 1..];
        let close = rest.iter().position(|&b| b == b'}')?;
        (close > 0).then(|| &rest[..close])
    });
    let mut crc = 0u16;
    for &byte in tagged.unwrap_or(key) {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x1021
            };
        }
    }
    crc % SLOTS
}

/// The key that decides which node of a cluster runs a command.
fn routing_key(words: &[Vec<u8>]) -> Option<&[u8]> {
    let name = String::from_utf8_lossy(words.first()?).to_ascii_uppercase();
    let at = match name.as_str() {
        "PING" | "ECHO" | "INFO" | "DBSIZE" | "TIME" | "SCAN" | "RANDOMKEY" | "CONFIG" | "ACL"
        | "SLOWLOG" | "CLUSTER" | "ROLE" | "SENTINEL" | "LASTSAVE" | "PUBSUB" => return None,
        "MEMORY" | "OBJECT" | "XINFO" | "BITOP" | "ZUNION" | "ZINTER" | "ZDIFF" | "SINTERCARD" => 2,
        _ => 1,
    };
    words.get(at).map(Vec::as_slice)
}

/// One cell of a reply: text as it is, other bytes escaped, a list in brackets.
fn cell(value: &Value) -> Option<String> {
    let text = |bytes: &[u8]| match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => escape(bytes),
    };
    let list = |items: &mut dyn Iterator<Item = &Value>| {
        let items: Vec<_> = items
            .map(|item| cell(item).unwrap_or_else(|| "(nil)".into()))
            .collect();
        format!("[{}]", items.join(", "))
    };
    match value {
        Value::Nil => None,
        Value::Int(number) => Some(number.to_string()),
        Value::BulkString(bytes) => Some(text(bytes)),
        Value::SimpleString(text) => Some(text.clone()),
        Value::Okay => Some("OK".into()),
        Value::Double(number) => Some(number.to_string()),
        Value::Boolean(value) => Some(value.to_string()),
        Value::Array(items) | Value::Set(items) => Some(list(&mut items.iter())),
        Value::Map(pairs) => Some(list(&mut pairs.iter().flat_map(|(k, v)| [k, v]))),
        other => Some(format!("{other:?}")),
    }
}

/// A reply as the columns and rows of the results grid.
fn table(words: &[Vec<u8>], reply: Value) -> (Vec<String>, Vec<Vec<Option<String>>>) {
    let name = String::from_utf8_lossy(&words[0]).to_ascii_uppercase();
    let has = |word: &str| {
        words
            .iter()
            .any(|w| w.eq_ignore_ascii_case(word.as_bytes()))
    };
    let pairs = match name.as_str() {
        "HGETALL" => Some(["field", "value"]),
        "CONFIG" => Some(["setting", "value"]),
        _ if name.starts_with('Z') && has("WITHSCORES") => Some(["member", "score"]),
        _ => None,
    };
    let columns = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect();
    match reply {
        Value::Array(items) | Value::Set(items) => match pairs {
            Some(names) if items.len().is_multiple_of(2) => (
                columns(&names),
                items
                    .chunks(2)
                    .map(|pair| vec![cell(&pair[0]), cell(&pair[1])])
                    .collect(),
            ),
            _ => (
                columns(&["#", "value"]),
                (1..)
                    .zip(&items)
                    .map(|(n, item): (usize, _)| vec![Some(n.to_string()), cell(item)])
                    .collect(),
            ),
        },
        // These answer with a text of many lines.
        reply => match cell(&reply) {
            Some(text) if matches!(name.as_str(), "INFO" | "CLUSTER") && text.contains('\n') => (
                columns(&["value"]),
                text.lines()
                    .filter(|line| !line.is_empty())
                    .map(|line| vec![Some(line.to_owned())])
                    .collect(),
            ),
            value => (columns(&["value"]), vec![vec![value]]),
        },
    }
}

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
    /// Opens a connection to `address` on database `db`, signing in if `sign_in`.
    /// With TLS, the certificate is checked against the system's authorities and
    /// the name in `address`.
    async fn open(&self, address: &Address, db: i64, sign_in: bool) -> Result<Link> {
        let profile = &self.profile;
        let (host, port) = address;
        let mut info = RedisConnectionInfo::default().set_db(db);
        if sign_in && !profile.user.is_empty() {
            info = info.set_username(&profile.user);
        }
        if sign_in && !self.password.is_empty() {
            info = info.set_password(&self.password);
        }
        let attempt = async {
            match &self.tunnel {
                Some(tunnel) => {
                    let stream = tunnel.stream(host, *port).await?;
                    self.secured(&info, host, stream).await
                }
                None => {
                    let stream = TcpStream::connect((host.as_str(), *port))
                        .await
                        .map_err(|e| DbError::new(ErrorKind::Connection, e.to_string()))?;
                    self.secured(&info, host, stream).await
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

    async fn secured<S>(&self, info: &RedisConnectionInfo, host: &str, stream: S) -> Result<Link>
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
        let name = rustls::pki_types::ServerName::try_from(host.to_owned())
            .map_err(|e| DbError::new(ErrorKind::Connection, e.to_string()))?;
        let secure = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(name, stream)
            .await
            .map_err(|e| DbError::new(ErrorKind::Connection, e.to_string()))?;
        handshake(info, secure).await.map_err(failed)
    }
}

/// Sends a command without the gate: only for what finds the servers, before
/// there is a session.
async fn discover<T: FromRedisValue>(link: &mut Link, cmd: &Cmd) -> redis::RedisResult<T> {
    if let Err(error) = redis_gate::check(&words(cmd), false) {
        return Err(std::io::Error::other(error.message).into());
    }
    cmd.query_async(&mut link.conn).await
}

/// Asks the Sentinels where the master is. They are asked without signing in,
/// and with the profile's user and password only if they demand it.
async fn sentinel_master(server: &Server, sentinels: &[Address], name: &str) -> Result<Address> {
    let mut cmd = command("SENTINEL");
    cmd.arg("GET-MASTER-ADDR-BY-NAME").arg(name);
    let mut last = DbError::other("Sentinel does not know the master {0}").arg(name);
    for sentinel in sentinels {
        for sign_in in [false, true] {
            let mut link = match server.open(sentinel, 0, sign_in).await {
                Ok(link) => link,
                Err(error) => {
                    last = error;
                    continue;
                }
            };
            match discover::<Option<(String, u16)>>(&mut link, &cmd).await {
                Ok(Some(master)) => return Ok(master),
                Ok(None) => break,
                Err(error) => {
                    let demands = error.code() == Some("NOAUTH");
                    last = db_error(error, &server.password);
                    last.kind = ErrorKind::Connection;
                    if !demands {
                        break;
                    }
                }
            }
        }
    }
    Err(last)
}

/// The masters of a cluster and the slots each holds, as `CLUSTER SLOTS` of the
/// node at `seed` says.
async fn cluster_slots(
    server: &Server,
    link: &mut Link,
    seed: &Address,
) -> Result<(Vec<Address>, Vec<(u16, u16, usize)>)> {
    let mut cmd = command("CLUSTER");
    cmd.arg("SLOTS");
    let ranges: Vec<Vec<Value>> = discover(link, &cmd)
        .await
        .map_err(|e| db_error(e, &server.password))?;
    let unreadable = || DbError::new(ErrorKind::Connection, "The cluster did not say its nodes");
    let mut nodes: Vec<Address> = Vec::new();
    let mut slots = Vec::new();
    for range in ranges {
        let [start, end, master, ..] = range.as_slice() else {
            return Err(unreadable());
        };
        let (Value::Int(start), Value::Int(end), Value::Array(master)) = (start, end, master)
        else {
            return Err(unreadable());
        };
        let [host, Value::Int(port), ..] = master.as_slice() else {
            return Err(unreadable());
        };
        // A node that does not say its address is where it was asked.
        let host = cell(host)
            .filter(|h| !h.is_empty() && h != "?")
            .unwrap_or_else(|| seed.0.clone());
        let address = (host, u16::try_from(*port).map_err(|_| unreadable())?);
        let node = nodes.iter().position(|a| *a == address).unwrap_or_else(|| {
            nodes.push(address);
            nodes.len() - 1
        });
        slots.push((*start as u16, *end as u16, node));
    }
    if nodes.is_empty() {
        return Err(unreadable());
    }
    Ok((nodes, slots))
}

/// The connections to the database the session is on: one, or one for each
/// master of a cluster.
struct Router {
    links: Vec<(Address, Link)>,
    /// First and last slot, and the link that holds them. Empty outside a cluster.
    slots: Vec<(u16, u16, usize)>,
}

impl Router {
    async fn cluster(server: &Server, seeds: &[Address]) -> Result<Self> {
        let mut last = DbError::new(ErrorKind::Connection, "The cluster did not say its nodes");
        for seed in seeds {
            let found = async {
                let mut link = server.open(seed, 0, true).await?;
                cluster_slots(server, &mut link, seed).await
            };
            match found.await {
                Ok((nodes, slots)) => {
                    let mut links = Vec::new();
                    for address in nodes {
                        let link = server.open(&address, 0, true).await?;
                        links.push((address, link));
                    }
                    return Ok(Self { links, slots });
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// The link that holds `key`.
    fn route(&self, key: &[u8]) -> usize {
        let slot = slot(key);
        self.slots
            .iter()
            .find(|(start, end, _)| (*start..=*end).contains(&slot))
            .map_or(0, |&(_, _, node)| node)
    }

    fn link(&mut self, key: &[u8]) -> &mut Link {
        let node = self.route(key);
        &mut self.links[node].1
    }
}

pub struct RedisSession {
    server: Server,
    db: i64,
    mode: RedisMode,
    /// The addresses of the profile.
    seeds: Vec<Address>,
    /// The server of a standalone or Sentinel connection.
    address: Address,
    /// The database the session is on. Every write goes through it, one at a time.
    main: Mutex<Router>,
    /// A node answered that a key is elsewhere: the slots are read again.
    moved: AtomicBool,
    /// Stops the console script that is running.
    stop: Notify,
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

/// The commands that write a whole key, replacing one of the same name.
fn writes(key: &[u8], entry: &StoredKey) -> Result<Vec<Cmd>> {
    let mut commands = vec![keyed("DEL", key)];
    let mut add = |name: &str, words: Vec<Vec<u8>>, each: usize| {
        for chunk in words.chunks(CHUNK * each) {
            let mut cmd = keyed(name, key);
            cmd.arg(chunk);
            commands.push(cmd);
        }
    };
    match &entry.value {
        KeyValue::String { value } => add("SET", vec![unescape(value)], 1),
        KeyValue::Hash { fields } => add(
            "HSET",
            fields
                .iter()
                .flat_map(|(f, v)| [unescape(f), unescape(v)])
                .collect(),
            2,
        ),
        KeyValue::List { items } => add("RPUSH", items.iter().map(|i| unescape(i)).collect(), 1),
        KeyValue::Set { members } => add("SADD", members.iter().map(|m| unescape(m)).collect(), 1),
        KeyValue::Zset { members } => add(
            "ZADD",
            members
                .iter()
                .flat_map(|(m, s)| [unescape(s), unescape(m)])
                .collect(),
            2,
        ),
        KeyValue::Other => return Err(DbError::other("This key type cannot be shown yet.")),
    }
    if let Some(left) = entry.ttl_ms {
        let mut expire = keyed("PEXPIRE", key);
        expire.arg(left);
        commands.push(expire);
    }
    Ok(commands)
}

/// An entry of `SLOWLOG GET`: id, time, microseconds, arguments, client and name.
fn slow_command(entry: &[Value], node: Option<String>) -> Option<SlowCommand> {
    let [
        _,
        Value::Int(at),
        Value::Int(micros),
        Value::Array(args),
        rest @ ..,
    ] = entry
    else {
        return None;
    };
    let words: Vec<Vec<u8>> = args
        .iter()
        .map(|arg| match arg {
            Value::BulkString(bytes) => bytes.clone(),
            other => cell(other).unwrap_or_default().into_bytes(),
        })
        .collect();
    let client: Vec<_> = rest
        .iter()
        .filter_map(cell)
        .filter(|text| !text.is_empty())
        .collect();
    Some(SlowCommand {
        at: u64::try_from(*at).ok()?,
        micros: u64::try_from(*micros).ok()?,
        command: redact::redis_shown(&words),
        client: client.join(" "),
        node,
    })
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
        let options = profile.redis.clone().unwrap_or_default();
        let mode = options.mode;
        if mode == RedisMode::Cluster && db != 0 {
            return Err(DbError::other("A Redis Cluster has only database 0"));
        }
        let master = options.master.trim().to_owned();
        if mode == RedisMode::Sentinel && master.is_empty() {
            return Err(DbError::other("Give the name of the Sentinel master"));
        }
        let seeds = match mode {
            RedisMode::Standalone => vec![(profile.host.clone(), profile.port)],
            RedisMode::Sentinel | RedisMode::Cluster => addresses(&profile.host, profile.port)?,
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
        let address = match mode {
            RedisMode::Sentinel => sentinel_master(&server, &seeds, &master).await?,
            RedisMode::Standalone | RedisMode::Cluster => seeds[0].clone(),
        };
        let router = match mode {
            RedisMode::Cluster => Router::cluster(&server, &seeds).await?,
            RedisMode::Standalone | RedisMode::Sentinel => Router {
                links: vec![(address.clone(), server.open(&address, db, true).await?)],
                slots: Vec::new(),
            },
        };
        let session = Self {
            server,
            db,
            mode,
            seeds,
            address,
            main: Mutex::new(router),
            moved: Default::default(),
            stop: Default::default(),
            others: Default::default(),
            writable: AtomicBool::new(writable),
        };
        session.check_signed_in().await?;
        session.check_mode().await?;
        Ok(session)
    }

    /// Connecting says nothing to a server that wants a password and got none: it
    /// refuses only the commands that follow.
    async fn check_signed_in(&self) -> Result<()> {
        let mut router = self.lock().await?;
        let link = &mut router.links[0].1;
        match discover::<Value>(link, &command("PING")).await {
            // A user that may not `PING` has signed in all the same.
            Err(error) if error.code() == Some("NOAUTH") => {
                let mut error = db_error(error, &self.server.password);
                error.kind = ErrorKind::Connection;
                error.hint = Some("Check the user and the password.".to_owned());
                Err(error)
            }
            _ => Ok(()),
        }
    }

    /// Refuses a server that is not what the profile says.
    async fn check_mode(&self) -> Result<()> {
        // A user that may not read the server's information is let through.
        let found = self.info("server", "redis_mode").await;
        match (self.mode, found.as_deref()) {
            (RedisMode::Standalone, Some("cluster")) => Err(DbError::other(
                "This server is part of a Redis Cluster: choose the Cluster mode",
            )),
            (RedisMode::Standalone, Some("sentinel")) => Err(DbError::other(
                "This server is a Sentinel: choose the Sentinel mode",
            )),
            _ => Ok(()),
        }?;
        if self.mode == RedisMode::Sentinel {
            let mut router = self.lock().await?;
            let role: Vec<Value> = self.query(&mut router.links[0].1, &command("ROLE")).await?;
            if role.first().and_then(cell).as_deref() != Some("master") {
                return Err(DbError::new(
                    ErrorKind::Connection,
                    "The server that Sentinel named is not the master. Try again.",
                ));
            }
        }
        Ok(())
    }

    /// The connections, with the slots read again if a key has moved.
    async fn lock(&self) -> Result<MutexGuard<'_, Router>> {
        let mut router = self.main.lock().await;
        if self.mode == RedisMode::Cluster && self.moved.load(Ordering::SeqCst) {
            *router = Router::cluster(&self.server, &self.seeds).await?;
            self.moved.store(false, Ordering::SeqCst);
        }
        Ok(router)
    }

    fn failed(&self, error: redis::RedisError) -> DbError {
        if self.mode == RedisMode::Cluster
            && (error.is_io_error() || matches!(error.code(), Some("MOVED")))
        {
            self.moved.store(true, Ordering::SeqCst);
        }
        let retry = matches!(error.code(), Some("MOVED" | "ASK"));
        let mut failed = db_error(error, &self.server.password);
        if retry {
            failed.hint = Some("The cluster moved this key. Try again.".to_owned());
        }
        failed
    }

    /// The only way a command leaves the session.
    async fn query<T: FromRedisValue>(&self, link: &mut Link, cmd: &Cmd) -> Result<T> {
        redis_gate::check(&words(cmd), self.writable())?;
        cmd.query_async(&mut link.conn)
            .await
            .map_err(|e| self.failed(e))
    }

    /// As [`Self::query`], for commands sent together.
    async fn pipeline<T: FromRedisValue>(&self, link: &mut Link, pipe: &Pipeline) -> Result<T> {
        for cmd in pipe.cmd_iter() {
            redis_gate::check(&words(cmd), self.writable())?;
        }
        pipe.query_async(&mut link.conn)
            .await
            .map_err(|e| self.failed(e))
    }

    async fn info(&self, section: &str, name: &str) -> Option<String> {
        let mut router = self.lock().await.ok()?;
        let mut cmd = command("INFO");
        cmd.arg(section);
        let text: String = self.query(&mut router.links[0].1, &cmd).await.ok()?;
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

    /// Every element of a key, as its `SCAN` command gives them.
    async fn all(&self, link: &mut Link, name: &str, key: &[u8]) -> Result<Vec<Vec<u8>>> {
        let mut all = Vec::new();
        let mut cursor = 0u64;
        loop {
            let mut scan = keyed(name, key);
            scan.arg(cursor).arg("COUNT").arg(SCAN_COUNT);
            let (next, batch): (u64, Vec<Vec<u8>>) = self.query(link, &scan).await?;
            all.extend(batch);
            cursor = next;
            if cursor == 0 {
                return Ok(all);
            }
        }
    }

    /// Writes a whole key in one transaction, which does nothing if the key
    /// changes after it was looked for.
    async fn put(
        &self,
        link: &mut Link,
        key: &[u8],
        entry: &StoredKey,
        replace: bool,
    ) -> Result<bool> {
        self.query::<()>(link, &keyed("WATCH", key)).await?;
        let there: u64 = self.query(link, &keyed("EXISTS", key)).await?;
        if there > 0 && !replace {
            return Ok(false);
        }
        let mut pipe = redis::pipe();
        pipe.atomic();
        for cmd in writes(key, entry)? {
            pipe.add_command(cmd);
        }
        let done: Option<Vec<Value>> = self.pipeline(link, &pipe).await?;
        // `EXEC` answers nothing when the watched key changed.
        let done = done.ok_or_else(|| {
            DbError::other("The key changed since it was read. Nothing was written.")
        })?;
        // A command of a transaction can fail while the others run.
        if let Some(Value::ServerError(error)) =
            done.iter().find(|v| matches!(v, Value::ServerError(_)))
        {
            return Err(DbError::other(format!("{error:?}")));
        }
        Ok(true)
    }

    /// Runs the commands of a console script, one per line. All of them are
    /// checked before the first is sent.
    async fn run_script(&self, script: &str, limit: usize, sink: EventSink<'_>) -> Result<()> {
        let lines = redis_script::lines(script);
        let mut commands = Vec::new();
        for line in &lines {
            let at = |mut error: DbError| {
                error.line = Some(line.number);
                error
            };
            let words = line
                .words
                .as_ref()
                .ok_or_else(|| at(DbError::new(ErrorKind::Sql, "A quote is not closed")))?;
            let class = redis_gate::classify(words).map_err(at)?;
            if class != redis_gate::Class::Read {
                self.require_writable().map_err(at)?;
            }
            commands.push((line.number, words));
        }
        let stopped = self.stop.notified();
        tokio::pin!(stopped);
        // From here on, a cancel is not missed.
        stopped.as_mut().enable();
        for (number, words) in commands {
            let mut cmd = command(&String::from_utf8_lossy(&words[0]));
            for word in &words[1..] {
                cmd.arg(word.as_slice());
            }
            let run = async {
                let mut router = self.lock().await?;
                let node = routing_key(words).map_or(0, |key| router.route(key));
                self.query::<Value>(&mut router.links[node].1, &cmd).await
            };
            let reply = tokio::select! {
                reply = run => reply,
                () = &mut stopped => {
                    let mut error = DbError::new(ErrorKind::Cancelled, "Query cancelled");
                    error.hint = Some("A command already sent may still have run.".to_owned());
                    Err(error)
                }
            };
            let reply = reply.map_err(|mut error| {
                if error.kind == ErrorKind::Other {
                    error.kind = ErrorKind::Sql;
                }
                error.line = Some(number);
                error
            })?;
            let (names, mut rows) = table(words, reply);
            let truncated = rows.len() > limit;
            rows.truncate(limit);
            let mut clipped = false;
            for value in rows.iter_mut().flatten().flatten() {
                if value.len() > MAX_BYTES {
                    value.truncate(value.floor_char_boundary(MAX_BYTES));
                    clipped = true;
                }
            }
            sink(QueryEvent::Columns { names });
            sink(QueryEvent::Rows { rows });
            sink(QueryEvent::StatementEnd {
                affected: 0,
                truncated,
                clipped,
            });
        }
        Ok(())
    }

    /// The databases of the server, or those in use if it does not say how many.
    async fn databases(&self) -> Result<Vec<i64>> {
        if self.mode == RedisMode::Cluster {
            return Ok(vec![0]);
        }
        let mut cmd = command("CONFIG");
        cmd.arg("GET").arg("databases");
        let mut router = self.lock().await?;
        let link = &mut router.links[0].1;
        let count: Result<HashMap<String, i64>> = self.query(link, &cmd).await;
        if let Some(&count) = count.ok().as_ref().and_then(|map| map.get("databases")) {
            return Ok((0..count.min(1024)).collect());
        }
        let mut info = command("INFO");
        info.arg("keyspace");
        let text: String = self.query(link, &info).await.unwrap_or_default();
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
            let mut router = self.lock().await?;
            let mut keys = Vec::new();
            let mut more = false;
            for (_, link) in &mut router.links {
                let (found, cursor) = self.matching(link, pattern, 0, limit, rounds).await?;
                keys.extend(found);
                more |= cursor != 0;
            }
            return Ok((keys, more));
        } else {
            let mut others = self.others.lock().await;
            let link = match others.entry(db) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(self.server.open(&self.address, db, true).await?)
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
        // `node:cursor`: a cluster is scanned one master after another.
        let wrong = || DbError::other("Unknown cursor");
        let (mut node, mut at) = match cursor {
            None => (0, 0),
            Some(cursor) => {
                let (node, at) = cursor.split_once(':').ok_or_else(wrong)?;
                (
                    node.parse::<usize>().map_err(|_| wrong())?,
                    at.parse::<u64>().map_err(|_| wrong())?,
                )
            }
        };
        let mut router = self.lock().await?;
        let mut found = Vec::new();
        while node < router.links.len() && found.len() < PAGE {
            let link = &mut router.links[node].1;
            let (keys, next) = self
                .matching(link, pattern.as_bytes(), at, PAGE, SCAN_ROUNDS)
                .await?;
            if !keys.is_empty() {
                let mut types = redis::pipe();
                for key in &keys {
                    types.add_command(keyed("TYPE", key));
                }
                let types: Vec<String> = self.pipeline(link, &types).await?;
                found.extend(
                    keys.iter()
                        .zip(types)
                        // One that expired since the scan is left out.
                        .filter(|(_, kind)| kind != "none")
                        .map(|(key, kind)| KeyInfo {
                            key: escape(key),
                            kind,
                        }),
                );
            }
            at = next;
            if next != 0 {
                break;
            }
            node += 1;
        }
        Ok(KeyPage {
            keys: found,
            cursor: (node < router.links.len()).then(|| format!("{node}:{at}")),
        })
    }

    async fn read(&self, key: &str) -> Result<KeyDetails> {
        let mut router = self.lock().await?;
        self.details(router.link(&unescape(key)), key).await
    }

    async fn set_expiry(&self, key: &str, seconds: Option<u32>) -> Result<()> {
        self.require_writable()?;
        if seconds == Some(0) {
            return Err(DbError::other("The expiry must be at least 1 second"));
        }
        let raw = unescape(key);
        let mut router = self.lock().await?;
        let link = router.link(&raw);
        let kind: String = self.query(link, &keyed("TYPE", &raw)).await?;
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
        self.query(link, &cmd).await
    }

    async fn save(
        &self,
        key: &str,
        old: &KeyValue,
        new: &KeyValue,
        confirmed: bool,
    ) -> Result<SaveOutcome> {
        self.require_writable()?;
        let mut router = self.lock().await?;
        let link = router.link(&unescape(key));
        let outcome = self.write(link, key, old, new, confirmed).await;
        // `EXEC` ends the watch; anything else leaves it on the connection.
        let _ = self.query::<()>(link, &command("UNWATCH")).await;
        outcome
    }

    async fn delete(&self, key: &str, confirmed: bool) -> Result<()> {
        self.require_writable()?;
        if !confirmed {
            return Err(DbError::other("Deleting a key needs confirmation"));
        }
        let mut router = self.lock().await?;
        let raw = unescape(key);
        self.query(router.link(&raw), &keyed("DEL", &raw)).await
    }

    async fn dump(&self, key: &str) -> Result<Dump> {
        let raw = unescape(key);
        let mut router = self.lock().await?;
        let link = router.link(&raw);
        let kind: String = self.query(link, &keyed("TYPE", &raw)).await?;
        let value = match kind.as_str() {
            "none" => return Ok(Dump::Gone),
            "string" => {
                let bytes: Option<Vec<u8>> = self.query(link, &keyed("GET", &raw)).await?;
                let Some(bytes) = bytes else {
                    return Ok(Dump::Gone);
                };
                KeyValue::String {
                    value: escape(&bytes),
                }
            }
            "hash" => {
                let all = self.all(link, "HSCAN", &raw).await?;
                let pairs: BTreeMap<_, _> = all
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .cloned()
                    .map(Into::into)
                    .collect();
                KeyValue::Hash {
                    fields: pairs.iter().map(|(f, v)| (escape(f), escape(v))).collect(),
                }
            }
            "set" => {
                let all: BTreeSet<_> = self.all(link, "SSCAN", &raw).await?.into_iter().collect();
                KeyValue::Set {
                    members: all.iter().map(|m| escape(m)).collect(),
                }
            }
            "zset" => {
                let all = self.all(link, "ZSCAN", &raw).await?;
                let pairs: BTreeMap<_, _> = all
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .cloned()
                    .map(Into::into)
                    .collect();
                KeyValue::Zset {
                    members: pairs.iter().map(|(m, s)| (escape(m), escape(s))).collect(),
                }
            }
            "list" => {
                let mut items = Vec::new();
                loop {
                    let mut range = keyed("LRANGE", &raw);
                    range.arg(items.len()).arg(items.len() + CHUNK - 1);
                    let batch: Vec<Vec<u8>> = self.query(link, &range).await?;
                    let last = batch.len() < CHUNK;
                    items.extend(batch.iter().map(|item| escape(item)));
                    if last {
                        break;
                    }
                }
                KeyValue::List { items }
            }
            _ => return Ok(Dump::Unsupported),
        };
        let gone = match &value {
            KeyValue::Hash { fields } => fields.is_empty(),
            KeyValue::List { items } => items.is_empty(),
            KeyValue::Set { members } => members.is_empty(),
            KeyValue::Zset { members } => members.is_empty(),
            KeyValue::String { .. } | KeyValue::Other => false,
        };
        let left: i64 = self.query(link, &keyed("PTTL", &raw)).await?;
        if gone || left == -2 {
            return Ok(Dump::Gone);
        }
        Ok(Dump::Key(StoredKey {
            key: key.to_owned(),
            ttl_ms: u64::try_from(left).ok().map(|ms| ms.max(1)),
            value,
        }))
    }

    async fn existing(&self, keys: &[String]) -> Result<Vec<String>> {
        let mut router = self.lock().await?;
        let mut found = Vec::new();
        for key in keys {
            let raw = unescape(key);
            let there: u64 = self
                .query(router.link(&raw), &keyed("EXISTS", &raw))
                .await?;
            if there > 0 {
                found.push(key.clone());
            }
        }
        Ok(found)
    }

    async fn restore(&self, entry: &StoredKey, replace: bool) -> Result<bool> {
        self.require_writable()?;
        let raw = unescape(&entry.key);
        let mut router = self.lock().await?;
        let link = router.link(&raw);
        let outcome = self.put(link, &raw, entry, replace).await;
        // `EXEC` ends the watch; anything else leaves it on the connection.
        let _ = self.query::<()>(link, &command("UNWATCH")).await;
        outcome
    }

    async fn slowlog(&self) -> Result<SlowLog> {
        let mut router = self.lock().await?;
        let cluster = self.mode == RedisMode::Cluster;
        let mut threshold = None;
        let mut commands = Vec::new();
        for (address, link) in &mut router.links {
            let mut get = command("SLOWLOG");
            get.arg("GET").arg(SLOW_COMMANDS);
            let entries: Vec<Vec<Value>> = self.query(link, &get).await?;
            let node = cluster.then(|| format!("{}:{}", address.0, address.1));
            commands.extend(entries.iter().filter_map(|e| slow_command(e, node.clone())));
            let mut setting = command("CONFIG");
            setting.arg("GET").arg("slowlog-log-slower-than");
            // A user may be denied `CONFIG`.
            let found: Result<HashMap<String, i64>> = self.query(link, &setting).await;
            threshold = threshold.or(found.ok().and_then(|m| m.values().next().copied()));
        }
        commands.sort_by_key(|c| std::cmp::Reverse(c.micros));
        Ok(SlowLog {
            threshold_micros: threshold,
            commands,
        })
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
                let mut router = self.lock().await?;
                let users: Vec<String> = self.query(&mut router.links[0].1, &users).await?;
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

    async fn execute(&self, sql: &str, limit: usize, sink: EventSink<'_>) -> Result<()> {
        self.run_script(sql, limit, sink).await
    }

    async fn explain(&self, _: &str, _: ScriptSink<'_>) -> Result<serde_json::Value> {
        Err(unavailable())
    }

    async fn statement_stats(&self) -> Result<StatsSnapshot> {
        Err(unavailable())
    }

    async fn cancel(&self) -> Result<()> {
        self.stop.notify_waiters();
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

    async fn release(&self) -> Result<Release> {
        self.info("server", "redis_version")
            .await
            .and_then(|version| Version::parse(&version))
            .map(Into::into)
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
    fn places_a_key_in_the_slot_redis_does() {
        // Act
        let slot = slot(b"foo");

        // Assert
        assert_eq!(slot, 12182);
    }

    #[test]
    fn places_keys_with_one_tag_in_one_slot() {
        // Act
        let (first, second) = (slot(b"{cart}:1"), slot(b"{cart}:2"));

        // Assert
        assert_eq!(first, second);
    }

    #[test]
    fn reads_several_sentinels_from_one_host() {
        // Act
        let found = addresses("a, b:1,[::1]:2", 26379).unwrap();

        // Assert
        assert_eq!(
            found,
            [("a".into(), 26379), ("b".into(), 1), ("::1".into(), 2)]
        );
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
