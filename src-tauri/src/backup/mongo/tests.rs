use mongodb::bson::doc;

use super::*;
use crate::drivers::Mongo;

fn profile() -> Profile {
    Profile {
        id: "test".into(),
        name: "catalog".into(),
        engine: Engine::MongoDb,
        host: "db.example.com".into(),
        port: 27017,
        database: "admin".into(),
        user: "teiu".into(),
        ssl: SslMode::Require,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    }
}

fn tool_at() -> Tool {
    Tool {
        path: PathBuf::from("mongodump"),
        major: 100,
    }
}

fn arguments(command: &Command) -> String {
    let arguments: Vec<_> = command.get_args().map(|a| a.to_string_lossy()).collect();
    arguments.join(" ")
}

#[test]
fn keeps_the_password_out_of_the_arguments() {
    // Act
    let (command, _private) = connecting(&tool_at(), &profile(), "hunter2", None).unwrap();

    // Assert
    assert!(!arguments(&command).contains("hunter2"));
}

#[test]
fn keeps_a_connection_string_out_of_the_arguments() {
    // Arrange
    let mut profile = profile();
    profile.mongo = Some(Mongo {
        replica_set: String::new(),
        connection_string: true,
    });

    // Act
    let (command, _private) = connecting(
        &tool_at(),
        &profile,
        "mongodb://teiu:hunter2@db.example.com",
        None,
    )
    .unwrap();

    // Assert
    assert!(!arguments(&command).contains("hunter2"));
}

#[test]
fn removes_the_file_with_the_password_when_done() {
    // Arrange
    let (command, private) = connecting(&tool_at(), &profile(), "hunter2", None).unwrap();
    let file = private.as_ref().unwrap().path(CONFIG);

    // Act
    drop((command, private));

    // Assert
    assert!(!file.exists());
}

#[test]
fn refuses_to_connect_directly_for_a_tunneled_profile() {
    // Arrange
    let mut profile = profile();
    profile.ssh = Some(crate::drivers::Ssh {
        host: "bastion".into(),
        port: 22,
        user: "me".into(),
        method: crate::drivers::SshMethod::Agent,
        key_file: String::new(),
    });

    // Act
    let result = connecting(&tool_at(), &profile, "hunter2", None);

    // Assert
    assert_eq!(result.err().unwrap().kind, ErrorKind::Ssh);
}

#[test]
fn moves_the_database_of_a_connection_string_to_the_auth_source() {
    // Act
    let uri = without_database("mongodb://a:b@h1,h2/shop?replicaSet=rs0");

    // Assert
    assert_eq!(uri, "mongodb://a:b@h1,h2/?replicaSet=rs0&authSource=shop");
}

#[test]
fn keeps_the_auth_source_a_connection_string_names() {
    // Act
    let uri = without_database("mongodb://a:b@h/shop?authSource=admin");

    // Assert
    assert_eq!(uri, "mongodb://a:b@h/?authSource=admin");
}

#[test]
fn refuses_to_restore_into_the_server_databases() {
    // Act
    let result = check_database("admin");

    // Assert
    assert!(result.is_err());
}

#[test]
fn refuses_a_database_name_read_as_a_pattern() {
    // Act
    let result = check_database("shop*");

    // Assert
    assert!(result.is_err());
}

/// An archive of one collection holding one document.
fn archive_of(databases: &[&str]) -> Vec<u8> {
    let mut bytes = ARCHIVE_MAGIC.to_vec();
    let add = |bytes: &mut Vec<u8>, document: Document| {
        document.to_writer(bytes).unwrap();
    };
    add(&mut bytes, doc! { "version": "0.1" });
    for database in databases {
        add(&mut bytes, doc! { "db": *database, "collection": "c" });
    }
    bytes.extend(TERMINATOR);
    for database in databases {
        add(
            &mut bytes,
            doc! { "db": *database, "collection": "c", "EOF": false },
        );
        add(&mut bytes, doc! { "_id": 1 });
        bytes.extend(TERMINATOR);
        add(
            &mut bytes,
            doc! { "db": *database, "collection": "c", "EOF": true },
        );
        bytes.extend(TERMINATOR);
    }
    bytes
}

#[test]
fn names_the_database_an_archive_holds() {
    // Act
    let database = inspect(archive_of(&["shop"]).as_slice(), &|| false);

    // Assert
    assert_eq!(database.unwrap(), "shop");
}

#[test]
fn refuses_an_archive_that_is_cut() {
    // Arrange
    let mut bytes = archive_of(&["shop"]);
    bytes.truncate(bytes.len() - 30);

    // Act
    let result = inspect(bytes.as_slice(), &|| false);

    // Assert
    assert!(result.is_err());
}

#[test]
fn refuses_an_archive_of_two_databases() {
    // Act
    let result = inspect(archive_of(&["shop", "other"]).as_slice(), &|| false);

    // Assert
    assert!(result.is_err());
}
