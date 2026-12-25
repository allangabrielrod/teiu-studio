//! What a tool does for each kind of engine. A tool that reaches a database is a
//! method of [`EngineTools`], so adding one makes every engine say how.

mod mongo;
mod redis;
mod sql;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;

use super::hidden::Hidden;
use crate::drivers::{DbError, Engine, Profile, Session};

/// What of the schema to describe; all of it when empty.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SchemaArgs {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub table: Option<String>,
    pub collection: Option<String>,
    /// A Redis `MATCH` pattern.
    pub pattern: Option<String>,
}

/// A MongoDB find. Filter, sort and projection are extended JSON.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FindArgs {
    pub database: String,
    pub collection: String,
    pub filter: String,
    pub sort: String,
    pub projection: String,
    pub skip: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReadArgs {
    /// SQL, CQL or one Redis command.
    pub query: Option<String>,
    /// For MongoDB, instead of `query`.
    pub find: Option<FindArgs>,
}

#[derive(Debug, Clone)]
pub enum Failure {
    /// A rule of the app, in its own words.
    Refused(String),
    /// What the database said.
    Database(DbError),
}

impl From<DbError> for Failure {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self::Refused(why)
    }
}

pub struct Reading {
    pub content: Value,
    /// Rows or documents in it.
    pub rows: u64,
}

/// One connection as a tool sees it.
pub struct Target<'a> {
    pub session: &'a dyn Session,
    pub profile: &'a Profile,
    pub hidden: &'a Hidden,
}

/// The seam between the tools and the engines.
#[async_trait]
pub trait EngineTools: Send + Sync {
    /// Refuses what the request alone shows, before anyone is asked and before
    /// connecting. Returns it as the user and the log will read it.
    fn check_read(&self, args: &ReadArgs, hidden: &Hidden) -> Result<String, String>;

    async fn run_read(
        &self,
        target: Target<'_>,
        args: &ReadArgs,
        rows: usize,
    ) -> Result<Reading, Failure>;

    async fn describe_schema(
        &self,
        target: Target<'_>,
        args: &SchemaArgs,
    ) -> Result<Value, Failure>;
}

pub fn tools_for(engine: Engine) -> Box<dyn EngineTools> {
    match engine {
        Engine::MongoDb => Box::new(mongo::Mongo),
        Engine::Redis => Box::new(redis::Redis),
        Engine::Postgres
        | Engine::Mysql
        | Engine::SqlServer
        | Engine::Oracle
        | Engine::Cassandra => Box::new(sql::Sql(engine)),
    }
}

/// How much text one answer holds, about.
const MAX_ANSWER: usize = 1 << 20;
