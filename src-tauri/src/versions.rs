//! The server versions the app supports, and what of it needs a newer one than the server is.
//!
//! The check only ever takes something away: it refuses a feature, and never changes how a
//! read-only or confirmed operation is done.

use serde::Serialize;

use crate::drivers::{DbError, Engine, ErrorKind, Result};

/// Major, minor and patch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// Reads the number a version starts with, as in `8.0.40-log`.
    pub fn parse(text: &str) -> Option<Self> {
        let number = text
            .trim()
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .next()?;
        let mut parts = number.split('.');
        let major = parts.next()?.parse().ok()?;
        let mut next = || parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        Some(Self(major, next(), next()))
    }
}

/// What answered: the engine's own server, or something that speaks its protocol.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Product {
    #[default]
    Own,
    MariaDb,
    /// Azure SQL, which has no version of its own and is always current.
    AzureSql,
}

/// The server a session is on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub product: Product,
}

impl From<Version> for Release {
    fn from(version: Version) -> Self {
        Self {
            version,
            product: Product::Own,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Feature {
    Plan,
    Structure,
    Backup,
    Profiler,
    VectorColumn,
    /// The users and permissions screen.
    Users,
    /// A session the server itself keeps read-only. Without it reads still run, in
    /// read-only transactions.
    ReadOnlySession,
}

/// What needs a newer server than the oldest one the app talks to.
const NEEDS: [(Engine, Feature, Version); 5] = [
    (Engine::Mysql, Feature::Users, Version(8, 0, 0)),
    (Engine::Mysql, Feature::Structure, Version(8, 0, 13)),
    (Engine::Mysql, Feature::Plan, Version(8, 3, 0)),
    (Engine::Mysql, Feature::VectorColumn, Version(9, 0, 0)),
    (Engine::Oracle, Feature::ReadOnlySession, Version(23, 0, 0)),
];

/// What MariaDB lacks, whatever its version.
const NOT_IN_MARIADB: [Feature; 5] = [
    Feature::Users,
    Feature::Structure,
    Feature::Plan,
    Feature::Backup,
    Feature::Profiler,
];

/// The oldest supported version of each engine. `SPEC.md` says why.
pub fn oldest_supported(engine: Engine) -> Version {
    match engine {
        Engine::Postgres => Version(15, 0, 0),
        Engine::Mysql => Version(8, 4, 0),
        // SQL Server 2017.
        Engine::SqlServer => Version(14, 0, 0),
        Engine::Oracle => Version(19, 0, 0),
        Engine::MongoDb => Version(7, 0, 0),
        Engine::Redis => Version(6, 2, 0),
        Engine::Cassandra => Version(4, 0, 0),
    }
}

/// A version as its product writes it, to `parts` numbers.
fn named(engine: Engine, version: Version, parts: usize) -> String {
    let Version(major, minor, patch) = version;
    if engine == Engine::SqlServer {
        let year = match major {
            13 => "2016",
            14 => "2017",
            15 => "2019",
            16 => "2022",
            17 => "2025",
            _ => return format!("SQL Server {major}.{minor}"),
        };
        return format!("SQL Server {year}");
    }
    let numbers = [major, minor, patch].map(|n| n.to_string());
    format!("{} {}", engine.name(), numbers[..parts].join("."))
}

/// The server's product and version, as `MySQL 8.4.3`.
fn server_name(engine: Engine, release: Release) -> String {
    match release.product {
        Product::AzureSql => "Azure SQL".to_owned(),
        Product::MariaDb => {
            let Version(major, minor, patch) = release.version;
            format!("MariaDB {major}.{minor}.{patch}")
        }
        // PostgreSQL has had two numbers since 10.
        Product::Own if engine == Engine::Postgres => named(engine, release.version, 2),
        Product::Own => named(engine, release.version, 3),
    }
}

/// A minimum, without the zeros that say nothing: `PostgreSQL 15`, `MySQL 8.0.13`.
fn minimum_name(engine: Engine, version: Version) -> String {
    let parts = match version {
        // MongoDB and Cassandra write their minor version even when it is zero.
        Version(_, 0, 0) if !matches!(engine, Engine::MongoDb | Engine::Cassandra) => 1,
        Version(_, _, 0) => 2,
        _ => 3,
    };
    named(engine, version, parts)
}

/// `None` when the server has the feature; otherwise the minimum that has it, which is
/// itself `None` when no version of the product does.
fn lacks(engine: Engine, release: Release, feature: Feature) -> Option<Option<Version>> {
    match release.product {
        Product::MariaDb => NOT_IN_MARIADB.contains(&feature).then_some(None),
        Product::AzureSql => None,
        Product::Own => NEEDS
            .iter()
            .find(|(e, f, needs)| *e == engine && *f == feature && release.version < *needs)
            .map(|(_, _, needs)| Some(*needs)),
    }
}

/// Refuses a feature the server does not have, saying which version has it.
pub fn require(engine: Engine, release: Release, feature: Feature) -> Result<()> {
    let server = server_name(engine, release);
    match lacks(engine, release, feature) {
        None => Ok(()),
        Some(None) => Err(DbError::new(
            ErrorKind::Other,
            "Not available for {0}: it is not supported",
        )
        .arg(server)),
        Some(Some(needs)) => Err(DbError::new(
            ErrorKind::Other,
            "{0} or later is needed. This server is {1}.",
        )
        .arg(minimum_name(engine, needs))
        .arg(server)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Support {
    Supported,
    Older,
    /// A product the app does not support, whatever its version.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Missing {
    pub feature: Feature,
    pub needs: Option<String>,
}

/// What the interface is told of the server on connecting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerInfo {
    pub name: String,
    pub oldest: String,
    pub support: Support,
    pub missing: Vec<Missing>,
}

pub fn server_info(engine: Engine, release: Release) -> ServerInfo {
    let oldest = oldest_supported(engine);
    let support = match release.product {
        Product::MariaDb => Support::Other,
        Product::Own if release.version < oldest => Support::Older,
        Product::Own | Product::AzureSql => Support::Supported,
    };
    let missing = [
        Feature::Plan,
        Feature::Structure,
        Feature::Backup,
        Feature::Profiler,
        Feature::VectorColumn,
        Feature::ReadOnlySession,
    ]
    .into_iter()
    .filter_map(|feature| {
        lacks(engine, release, feature).map(|needs| Missing {
            feature,
            needs: needs.map(|version| minimum_name(engine, version)),
        })
    })
    .collect();
    ServerInfo {
        name: server_name(engine, release),
        oldest: minimum_name(engine, oldest),
        support,
        missing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(major: u32, minor: u32, patch: u32) -> Release {
        Version(major, minor, patch).into()
    }

    #[test]
    fn reads_a_version_with_a_suffix() {
        // Act
        let version = Version::parse("8.0.40-log");

        // Assert
        assert_eq!(version, Some(Version(8, 0, 40)));
    }

    #[test]
    fn reads_no_version_from_text_without_a_number() {
        // Act
        let version = Version::parse("unknown");

        // Assert
        assert_eq!(version, None);
    }

    #[test]
    fn calls_a_version_below_the_oldest_supported_older() {
        // Act
        let info = server_info(Engine::Postgres, release(14, 12, 0));

        // Assert
        assert_eq!(info.support, Support::Older);
    }

    #[test]
    fn calls_the_oldest_supported_version_supported() {
        // Act
        let info = server_info(Engine::Redis, release(6, 2, 0));

        // Assert
        assert_eq!(info.support, Support::Supported);
    }

    #[test]
    fn calls_mariadb_another_product_whatever_its_number() {
        // Arrange
        let mariadb = Release {
            version: Version(11, 8, 2),
            product: Product::MariaDb,
        };

        // Act
        let info = server_info(Engine::Mysql, mariadb);

        // Assert
        assert_eq!(info.support, Support::Other);
    }

    #[test]
    fn does_not_call_azure_sql_old_for_its_number() {
        // Arrange
        let azure = Release {
            version: Version(12, 0, 2000),
            product: Product::AzureSql,
        };

        // Act
        let info = server_info(Engine::SqlServer, azure);

        // Assert
        assert_eq!(info.support, Support::Supported);
    }

    #[test]
    fn lists_what_an_older_server_cannot_do_with_the_version_that_can() {
        // Act
        let info = server_info(Engine::Mysql, release(8, 0, 40));

        // Assert
        assert_eq!(
            info.missing,
            [
                Missing {
                    feature: Feature::Plan,
                    needs: Some("MySQL 8.3".into()),
                },
                Missing {
                    feature: Feature::VectorColumn,
                    needs: Some("MySQL 9".into()),
                },
            ]
        );
    }

    #[test]
    fn refuses_a_feature_saying_which_version_has_it() {
        // Act
        let error = require(Engine::Mysql, release(8, 0, 12), Feature::Structure).unwrap_err();

        // Assert
        assert_eq!(error.values.args, ["MySQL 8.0.13", "MySQL 8.0.12"]);
    }

    #[test]
    fn allows_a_feature_from_the_version_that_has_it() {
        // Act
        let allowed = require(Engine::Mysql, release(8, 0, 13), Feature::Structure);

        // Assert
        assert!(allowed.is_ok());
    }

    #[test]
    fn writes_a_postgresql_version_with_two_numbers() {
        // Act
        let info = server_info(Engine::Postgres, release(17, 10, 0));

        // Assert
        assert_eq!(info.name, "PostgreSQL 17.10");
    }

    #[test]
    fn writes_sql_server_by_its_year() {
        // Act
        let info = server_info(Engine::SqlServer, release(16, 0, 4175));

        // Assert
        assert_eq!(info.name, "SQL Server 2022");
    }
}
