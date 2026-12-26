//! MongoDB, through the official driver. It is not an SQL database: the tree and
//! [`DocumentStore`] are all a session offers, and the SQL operations of
//! [`Session`] refuse without sending anything.
//!
//! The server has no read-only session, so what a session can send is the guard:
//! it has no way to run a command, an aggregation or a script of the user's, and
//! every write (documents, imports, indexes, the profiler's level, a restored
//! database) checks that writing is enabled.

use crate::versions::{Release, Version};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, Document, doc};
use mongodb::error::{ErrorKind as Failure, WriteFailure};
use mongodb::options::{
    ClientOptions, ConnectionString, Credential, ServerAddress, Socks5Proxy, Tls, TlsOptions,
};
use mongodb::{Client, Collection};
use tokio::sync::watch;

use super::documents::{
    CollectionRef, CollectionStructure, DocumentPage, DocumentSink, DocumentStore, FindQuery,
    parse, show,
};
use super::{
    Change, ColumnDefinition, DbError, Engine, ErrorKind, EventSink, Node, NodeRef, Profile,
    Result, RowSink, SchemaDiagram, ScriptSink, Session, SslMode, StatsSnapshot, TableColumns,
    TableData, TableRef, TableStructure,
};
use crate::import::{Format, ImportData, Imported};
use crate::socks::Proxy;
use crate::ssh::{Forward, SshAccess, Tunnel};

const APP_NAME: &str = "Teiu Studio";
const TIMEOUT: Duration = Duration::from_secs(10);
/// What a query may take when the user sets no timeout.
const QUERY_TIMEOUT_SECS: u32 = 60;
/// Databases the server keeps its own things in.
const SYSTEM_DATABASES: [&str; 3] = ["admin", "config", "local"];

/// The hosts a connection string names, to show it by. Fails on an invalid one.
pub fn hosts_of(connection_string: &str) -> Result<String> {
    ConnectionString::parse(connection_string).map_err(|_| invalid_string())?;
    // A string the driver accepts has no unencoded `/` or `@` in its password.
    let rest = connection_string
        .split_once("://")
        .map_or("", |(_, rest)| rest);
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    Ok(authority
        .rsplit_once('@')
        .map_or(authority, |(_, hosts)| hosts)
        .to_owned())
}

/// The driver's own words may quote the string, password included.
fn invalid_string() -> DbError {
    DbError::new(
        ErrorKind::Connection,
        "The connection string is not valid. It starts with mongodb:// or mongodb+srv://, and special characters in the user and password are percent-encoded",
    )
}

/// Removes connection strings and the secret itself from a text of the driver.
pub(crate) fn scrub(text: &str, secret: &str) -> String {
    let mut text = if secret.is_empty() {
        text.to_owned()
    } else {
        text.replace(secret, "…")
    };
    for scheme in ["mongodb://", "mongodb+srv://"] {
        while let Some(at) = text.find(scheme) {
            let end = text[at..]
                .find(char::is_whitespace)
                .map_or(text.len(), |length| at + length);
            text.replace_range(at..end, "…");
        }
    }
    text
}

pub(super) fn db_error(error: mongodb::error::Error, secret: &str) -> DbError {
    let (kind, message) = match error.kind.as_ref() {
        Failure::Command(command) => (ErrorKind::Sql, command.message.clone()),
        Failure::Write(WriteFailure::WriteError(write)) => (ErrorKind::Sql, write.message.clone()),
        Failure::Authentication { message, .. } => (ErrorKind::Connection, message.clone()),
        Failure::ServerSelection { message, .. } => (ErrorKind::Connection, message.clone()),
        other => (ErrorKind::Other, other.to_string()),
    };
    DbError::new(kind, scrub(&message, secret))
}

fn unsupported<T>() -> Result<T> {
    Err(DbError::other("{0} does not support this").arg(Engine::MongoDb.name()))
}

pub struct MongoSession {
    pub(super) client: Client,
    pub(super) profile: Profile,
    /// The password or connection string, to keep it out of errors.
    secret: String,
    writable: AtomicBool,
    timeout: AtomicU32,
    /// Carries the connections of a tunneled profile, and closes with the session.
    proxy: Option<Proxy>,
}

/// How the profile and its secret reach the server.
async fn options(profile: &Profile, secret: &str) -> Result<ClientOptions> {
    let mongo = profile.mongo.clone().unwrap_or_default();
    let mut options = if mongo.connection_string {
        ClientOptions::parse(secret)
            .await
            .map_err(|_| invalid_string())?
    } else {
        let mut options = ClientOptions::builder()
            .hosts(vec![ServerAddress::Tcp {
                host: profile.host.clone(),
                port: Some(profile.port),
            }])
            .build();
        if mongo.replica_set.is_empty() {
            // As `mongosh` does for one host: its own view of the set may name
            // hosts that cannot be reached from here.
            options.direct_connection = Some(true);
        } else {
            options.repl_set_name = Some(mongo.replica_set);
        }
        if !profile.user.is_empty() {
            options.credential = Some(
                Credential::builder()
                    .username(profile.user.clone())
                    .password(secret.to_owned())
                    .source(Some(profile.database.clone()).filter(|d| !d.is_empty()))
                    .build(),
            );
        }
        // The driver checks the certificate, against Mozilla's list of authorities.
        options.tls = Some(match profile.ssl {
            SslMode::Off => Tls::Disabled,
            _ => Tls::Enabled(TlsOptions::default()),
        });
        options
    };
    options.app_name = Some(APP_NAME.to_owned());
    options.connect_timeout = Some(TIMEOUT);
    options.server_selection_timeout = Some(TIMEOUT);
    Ok(options)
}

impl MongoSession {
    /// Connects without any trusted SSH host, so a tunneled profile is refused
    /// unless opened with [`MongoSession::connect_with`].
    pub async fn connect(profile: Profile, secret: String) -> Result<Self> {
        Self::connect_with(profile, secret, &SshAccess::default()).await
    }

    pub async fn connect_with(profile: Profile, secret: String, ssh: &SshAccess) -> Result<Self> {
        let proxy = match &profile.ssh {
            Some(settings) => Some(Proxy::open(Tunnel::open(settings, ssh).await?).await?),
            None => None,
        };
        let mut options = options(&profile, &secret).await?;
        if let Some(proxy) = &proxy {
            options.socks5_proxy = Some(
                Socks5Proxy::builder()
                    .host(proxy.address().ip().to_string())
                    .port(Some(proxy.address().port()))
                    .authentication(Some((proxy.user.clone(), proxy.password.clone())))
                    .build(),
            );
        }
        let client = Client::with_options(options).map_err(|e| db_error(e, &secret))?;
        // Unlike a ping, this needs the sign-in the server asks for.
        if let Err(error) = client
            .list_database_names()
            .authorized_databases(true)
            .await
        {
            if let Some(failure) = proxy.as_ref().and_then(Proxy::failure) {
                return Err(failure);
            }
            let mut error = db_error(error, &secret);
            error.kind = ErrorKind::Connection;
            error.hint = Some(
                "Check the host, the port, the user, the password, the auth database and TLS"
                    .to_owned(),
            );
            return Err(error);
        }
        Ok(Self {
            writable: AtomicBool::new(!profile.opens_read_only()),
            client,
            profile,
            secret,
            timeout: Default::default(),
            proxy,
        })
    }

    pub(super) fn failed(&self, error: mongodb::error::Error) -> DbError {
        db_error(error, &self.secret)
    }

    pub(super) fn max_time(&self) -> Duration {
        let seconds = match self.timeout.load(Ordering::SeqCst) {
            0 => QUERY_TIMEOUT_SECS,
            seconds => seconds,
        };
        Duration::from_secs(seconds.into())
    }

    pub(super) fn collection(&self, target: &CollectionRef) -> Collection<Document> {
        self.client
            .database(&target.database)
            .collection(&target.name)
    }

    pub(super) fn may_write(&self) -> Result<()> {
        if !self.writable() {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        Ok(())
    }

    /// The collection to write to, if writing is enabled.
    pub(super) fn writing(&self, target: &CollectionRef) -> Result<Collection<Document>> {
        self.may_write()?;
        // Users, roles and view definitions live in these.
        if target.name.starts_with("system.") {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "System collections cannot be changed here",
            ));
        }
        Ok(self.collection(target))
    }

    /// Matches the stored document only while it is still what was loaded.
    fn unchanged(original: &str) -> Result<(Bson, Document)> {
        let original = parse(original)?;
        let id = original
            .get("_id")
            .cloned()
            .ok_or_else(|| DbError::other("A document without _id cannot be changed"))?;
        let filter = doc! {
            "_id": id.clone(),
            "$expr": { "$eq": ["$$ROOT", { "$literal": original }] },
        };
        Ok((id, filter))
    }

    async fn collections(&self, database: &str, views: bool) -> Result<Vec<String>> {
        let filter = if views {
            doc! { "type": "view" }
        } else {
            doc! { "type": { "$ne": "view" } }
        };
        let specifications: Vec<_> = self
            .client
            .database(database)
            .list_collections()
            .filter(filter)
            .authorized_collections(true)
            .await
            .map_err(|e| self.failed(e))?
            .try_collect()
            .await
            .map_err(|e| self.failed(e))?;
        let mut names: Vec<_> = specifications
            .into_iter()
            .map(|c| c.name)
            .filter(|name| !name.starts_with("system."))
            .collect();
        names.sort();
        Ok(names)
    }

    async fn users(&self) -> Result<Vec<String>> {
        let admin = self.client.database("admin");
        let all = admin
            .run_command(doc! { "usersInfo": { "forAllDBs": true } })
            .await;
        // Without the privilege to list everyone, those of the auth database.
        let reply = match all {
            Ok(reply) => reply,
            Err(_) => self
                .client
                .database(&self.profile.database)
                .run_command(doc! { "usersInfo": 1 })
                .await
                .map_err(|e| self.failed(e))?,
        };
        let users = reply.get_array("users").map(Vec::as_slice);
        let mut names: Vec<_> = users
            .unwrap_or_default()
            .iter()
            .filter_map(Bson::as_document)
            .filter_map(|user| {
                let name = user.get_str("user").ok()?;
                let database = user.get_str("db").ok()?;
                Some(format!("{name}@{database}"))
            })
            .collect();
        names.sort();
        Ok(names)
    }
}

fn folder(label: &str, icon: &'static str, kind: &str, database: Option<&str>) -> Node {
    Node {
        label: label.to_owned(),
        icon,
        dir: true,
        expandable: true,
        node: NodeRef {
            kind: kind.to_owned(),
            database: database.map(str::to_owned),
            ..Default::default()
        },
    }
}

fn leaf(label: String, icon: &'static str, kind: &str, database: Option<&str>) -> Node {
    Node {
        icon,
        dir: false,
        expandable: false,
        node: NodeRef {
            kind: kind.to_owned(),
            database: database.map(str::to_owned),
            name: Some(label.clone()),
            ..Default::default()
        },
        label,
    }
}

#[async_trait]
impl DocumentStore for MongoSession {
    async fn find(
        &self,
        target: &CollectionRef,
        query: &FindQuery,
        skip: u64,
        limit: u32,
    ) -> Result<DocumentPage> {
        let (filter, sort, projection) = query.parse()?;
        let collection = self.collection(target);
        let mut find = collection
            .find(filter.clone())
            .skip(skip)
            .limit(limit.into())
            .max_time(self.max_time());
        let whole = projection.is_none();
        if let Some(sort) = sort {
            find = find.sort(sort);
        }
        if let Some(projection) = projection {
            find = find.projection(projection);
        }
        let found: Vec<Document> = find
            .await
            .map_err(|e| self.failed(e))?
            .try_collect()
            .await
            .map_err(|e| self.failed(e))?;
        // Counting a large collection can take long; the documents still show.
        let total = collection
            .count_documents(filter)
            .max_time(self.max_time())
            .await
            .ok();
        Ok(DocumentPage {
            documents: found
                .iter()
                .map(|document| {
                    let mut shown = show(document);
                    // Saving part of a document would drop the rest of it.
                    shown.editable &= whole;
                    shown
                })
                .collect(),
            total,
        })
    }

    async fn explain_documents(
        &self,
        target: &CollectionRef,
        query: &FindQuery,
    ) -> Result<serde_json::Value> {
        self.explain_find(target, query).await
    }

    async fn read(
        &self,
        target: &CollectionRef,
        query: &FindQuery,
        sink: DocumentSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        self.read_documents(target, query, sink, cancel).await
    }

    async fn add_from_file(
        &self,
        target: &CollectionRef,
        format: Format,
        text: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<Imported> {
        self.import_documents(target, format, text, cancel).await
    }

    async fn structure(&self, target: &CollectionRef) -> Result<CollectionStructure> {
        self.sample_structure(target).await
    }

    async fn create_index(&self, target: &CollectionRef, keys: &str, unique: bool) -> Result<()> {
        self.add_index(target, keys, unique).await
    }

    async fn drop_index(&self, target: &CollectionRef, name: &str) -> Result<()> {
        self.remove_index(target, name).await
    }

    async fn statistics(&self, database: &str) -> Result<StatsSnapshot> {
        self.profiled(database).await
    }

    async fn profiling_level(&self, database: &str) -> Result<i32> {
        self.level(database).await
    }

    async fn set_profiling_level(&self, database: &str, level: i32) -> Result<()> {
        self.set_level(database, level).await
    }

    async fn insert(&self, target: &CollectionRef, text: &str) -> Result<()> {
        let collection = self.writing(target)?;
        collection
            .insert_one(parse(text)?)
            .await
            .map_err(|e| self.failed(e))?;
        Ok(())
    }

    async fn replace(&self, target: &CollectionRef, original: &str, text: &str) -> Result<()> {
        let collection = self.writing(target)?;
        let (id, filter) = Self::unchanged(original)?;
        let document = parse(text)?;
        if document.get("_id").is_some_and(|new| *new != id) {
            return Err(DbError::other("The _id of a document cannot be changed"));
        }
        let outcome = collection
            .replace_one(filter, document)
            .await
            .map_err(|e| self.failed(e))?;
        if outcome.matched_count == 0 {
            return Err(stale());
        }
        Ok(())
    }

    async fn delete(&self, target: &CollectionRef, original: &str) -> Result<()> {
        let collection = self.writing(target)?;
        let (_, filter) = Self::unchanged(original)?;
        let outcome = collection
            .delete_one(filter)
            .await
            .map_err(|e| self.failed(e))?;
        if outcome.deleted_count == 0 {
            return Err(stale());
        }
        Ok(())
    }
}

fn stale() -> DbError {
    DbError::other("The document was changed or removed since it was found. Find it again")
}

#[async_trait]
impl Session for MongoSession {
    fn engine(&self) -> Engine {
        Engine::MongoDb
    }

    fn documents(&self) -> Option<&dyn DocumentStore> {
        Some(self)
    }

    async fn children(&self, node: &NodeRef) -> Result<Vec<Node>> {
        let database = node.database.as_deref();
        let inside = database.unwrap_or_default();
        Ok(match node.kind.as_str() {
            "server" => vec![
                folder("Databases", "database", "databases", None),
                folder("Users", "role", "users", None),
            ],
            "databases" => {
                let mut names = self
                    .client
                    .list_database_names()
                    .authorized_databases(true)
                    .await
                    .map_err(|e| self.failed(e))?;
                names.sort();
                names
                    .into_iter()
                    .map(|name| Node {
                        dir: false,
                        node: NodeRef {
                            kind: "database".to_owned(),
                            database: Some(name.clone()),
                            ..Default::default()
                        },
                        ..folder(&name, "database", "database", None)
                    })
                    .collect()
            }
            "database" => vec![
                folder("Collections", "collection", "collections", database),
                folder("Views", "view", "views", database),
                folder("Indexes", "index", "indexes", database),
            ],
            "collections" => self
                .collections(inside, false)
                .await?
                .into_iter()
                .map(|name| leaf(name, "collection", "collection", database))
                .collect(),
            "views" => self
                .collections(inside, true)
                .await?
                .into_iter()
                .map(|name| leaf(name, "view", "docview", database))
                .collect(),
            "indexes" => {
                let mut indexes = Vec::new();
                for collection in self.collections(inside, false).await? {
                    let names = self
                        .client
                        .database(inside)
                        .collection::<Document>(&collection)
                        .list_index_names()
                        .await
                        .map_err(|e| self.failed(e))?;
                    indexes.extend(names.into_iter().map(|index| {
                        leaf(format!("{collection}.{index}"), "index", "index", database)
                    }));
                }
                indexes
            }
            "users" => self
                .users()
                .await?
                .into_iter()
                .map(|name| leaf(name, "role", "role", None))
                .collect(),
            _ => Vec::new(),
        })
    }

    async fn execute(&self, _: &str, _: usize, _: EventSink<'_>) -> Result<()> {
        unsupported()
    }

    async fn explain(&self, _: &str, _: ScriptSink<'_>) -> Result<serde_json::Value> {
        unsupported()
    }

    async fn statement_stats(&self) -> Result<StatsSnapshot> {
        unsupported()
    }

    /// A find cannot be stopped from here; its time limit ends it.
    async fn cancel(&self) -> Result<()> {
        Ok(())
    }

    async fn set_writable(&self, writable: bool) -> Result<()> {
        if writable && self.profile.read_only {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        self.writable.store(writable, Ordering::SeqCst);
        Ok(())
    }

    async fn set_query_timeout(&self, seconds: Option<u32>) -> Result<()> {
        self.timeout.store(seconds.unwrap_or(0), Ordering::SeqCst);
        Ok(())
    }

    async fn can_close(&self) -> bool {
        true
    }

    async fn estimate_rows(&self, _: &str) -> Result<Option<i64>> {
        Ok(None)
    }

    /// The collections and views, for the import and export screen.
    async fn completion(&self) -> Result<Vec<TableColumns>> {
        let databases = self
            .client
            .list_database_names()
            .authorized_databases(true)
            .await
            .map_err(|e| self.failed(e))?;
        let mut found = Vec::new();
        for database in databases
            .iter()
            .filter(|name| !SYSTEM_DATABASES.contains(&name.as_str()))
        {
            for view in [false, true] {
                // A database the user may not list is left out, not an error.
                let names = self.collections(database, view).await.unwrap_or_default();
                found.extend(names.into_iter().map(|table| TableColumns {
                    schema: database.clone(),
                    table,
                    view,
                    columns: Vec::new(),
                }));
            }
        }
        Ok(found)
    }

    async fn table_rows(&self, _: &TableRef, _: &str, _: usize) -> Result<TableData> {
        unsupported()
    }

    fn change_statements(&self, _: &TableRef, _: &[Change]) -> Result<Vec<String>> {
        unsupported()
    }

    async fn apply_changes(&self, _: &TableRef, _: &[Change], _: ScriptSink<'_>) -> Result<()> {
        unsupported()
    }

    async fn table_structure(&self, _: &TableRef) -> Result<TableStructure> {
        unsupported()
    }

    async fn schema_diagram(&self, _: &str, _: &str) -> Result<SchemaDiagram> {
        unsupported()
    }

    fn add_column_statement(&self, _: &TableRef, _: &ColumnDefinition) -> Result<String> {
        unsupported()
    }

    async fn add_column(
        &self,
        _: &TableRef,
        _: &ColumnDefinition,
        _: ScriptSink<'_>,
    ) -> Result<()> {
        unsupported()
    }

    async fn read_table(
        &self,
        _: &str,
        _: &str,
        _: RowSink<'_>,
        _: watch::Receiver<bool>,
    ) -> Result<()> {
        unsupported()
    }

    async fn import(&self, _: &ImportData, _: watch::Receiver<bool>) -> Result<Imported> {
        unsupported()
    }

    async fn release(&self) -> Result<Release> {
        let reply = self
            .client
            .database("admin")
            .run_command(doc! { "buildInfo": 1 })
            .await
            .map_err(|e| self.failed(e))?;
        reply
            .get_str("version")
            .ok()
            .and_then(Version::parse)
            .map(Into::into)
            .ok_or_else(|| DbError::other("The server did not say its version"))
    }

    fn writable(&self) -> bool {
        self.writable.load(Ordering::SeqCst)
    }

    /// `mongodump` and `mongorestore` take no proxy, so through a tunnel they
    /// reach one server at a local port, where a certificate cannot be checked.
    async fn forward(&self) -> Result<Option<Forward>> {
        let Some(proxy) = &self.proxy else {
            return Ok(None);
        };
        let mongo = self.profile.mongo.clone().unwrap_or_default();
        if mongo.connection_string
            || !mongo.replica_set.is_empty()
            || self.profile.ssl != SslMode::Off
        {
            return Err(DbError::new(
                ErrorKind::Ssh,
                "Backup and restore of MongoDB work through an SSH tunnel only for one host without TLS, given in the connection's fields",
            ));
        }
        proxy
            .forward(&self.profile.host, self.profile.port)
            .await
            .map(Some)
    }

    /// MongoDB creates a database with its first write; this only makes sure
    /// that a restore does not write into one that exists.
    async fn create_database(&self, name: &str) -> Result<()> {
        self.may_write()?;
        let names = self
            .client
            .list_database_names()
            .await
            .map_err(|e| self.failed(e))?;
        if names
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(name))
        {
            return Err(DbError::other("The database {0} already exists").arg(name));
        }
        Ok(())
    }

    async fn drop_database(&self, name: &str) -> Result<()> {
        self.may_write()?;
        if SYSTEM_DATABASES.contains(&name) {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "System collections cannot be changed here",
            ));
        }
        self.client
            .database(name)
            .drop()
            .await
            .map_err(|e| self.failed(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_a_connection_string_by_its_hosts_only() {
        // Act
        let hosts = hosts_of("mongodb://teiu:s%40cret@a:27017,b:27018/shop?replicaSet=rs0");

        // Assert
        assert_eq!(hosts.unwrap(), "a:27017,b:27018");
    }

    #[test]
    fn leaves_the_password_out_of_an_invalid_string_error() {
        // Act
        let error = hosts_of("mongodb://teiu:hunter2/x@host").unwrap_err();

        // Assert
        assert!(!format!("{error:?}").contains("hunter2"));
    }

    #[test]
    fn removes_a_connection_string_from_a_driver_text() {
        // Act
        let text = scrub("cannot use mongodb://teiu:hunter2@host/db here", "");

        // Assert
        assert_eq!(text, "cannot use … here");
    }

    #[test]
    fn removes_the_secret_from_a_driver_text() {
        // Act
        let text = scrub("bad password hunter2", "hunter2");

        // Assert
        assert_eq!(text, "bad password …");
    }
}
