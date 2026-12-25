//! Against the MongoDB of dev/docker-compose.yml. Skipped when no server answers,
//! unless `CI` is set.

use teiu_studio_lib::drivers::documents::{CollectionRef, DocumentStore, FindQuery};
use teiu_studio_lib::drivers::mongo::MongoSession;
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, ErrorKind, Mongo, NodeRef, Profile, Session, SslMode,
};

fn profile(environment: Environment, read_only: bool) -> Profile {
    Profile {
        id: "test".into(),
        name: "catalog".into(),
        engine: Engine::MongoDb,
        host: "127.0.0.1".into(),
        port: 57017,
        database: "admin".into(),
        user: "teiu".into(),
        ssl: SslMode::Off,
        environment,
        read_only,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    }
}

fn server_answers() -> bool {
    let address = "127.0.0.1:57017".parse().unwrap();
    let answers =
        std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(2)).is_ok();
    assert!(
        answers || std::env::var_os("CI").is_none(),
        "the MongoDB of dev/docker-compose.yml does not answer"
    );
    answers
}

/// A database of one test, dropped with it.
struct Scratch {
    database: String,
    collection: CollectionRef,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let database = self.database.clone();
        // A runtime of its own: a destructor cannot wait on the test's.
        let _ = std::thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async {
                let client = direct().await;
                let _ = client.database(&database).drop().await;
            });
        })
        .join();
    }
}

/// The driver itself, to prepare and check what the session should not.
async fn direct() -> mongodb::Client {
    mongodb::Client::with_uri_str("mongodb://teiu:teiu@127.0.0.1:57017/?directConnection=true")
        .await
        .unwrap()
}

/// A collection with one document, and a session that may write.
async fn scratch() -> Option<(Scratch, MongoSession)> {
    if !server_answers() {
        return None;
    }
    let database = format!("test_{}", uuid::Uuid::new_v4().simple());
    direct()
        .await
        .database(&database)
        .collection::<mongodb::bson::Document>("products")
        .insert_one(mongodb::bson::doc! { "_id": 1, "name": "lamp", "stock": 7_i64 })
        .await
        .unwrap();
    let scratch = Scratch {
        collection: CollectionRef {
            database: database.clone(),
            name: "products".into(),
        },
        database,
    };
    Some((scratch, open(Environment::Development, false).await))
}

async fn open(environment: Environment, read_only: bool) -> MongoSession {
    MongoSession::connect(profile(environment, read_only), "teiu".into())
        .await
        .unwrap()
}

async fn texts(session: &MongoSession, collection: &CollectionRef) -> Vec<String> {
    let page = session
        .find(collection, &FindQuery::default(), 0, 10)
        .await
        .unwrap();
    page.documents.into_iter().map(|d| d.text).collect()
}

#[tokio::test]
async fn finds_the_documents_that_match_the_filter() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };
    // Arrange
    let other = r#"{"_id": 2, "stock": 30}"#;
    session.insert(&scratch.collection, other).await.unwrap();

    // Act
    let page = session
        .find(
            &scratch.collection,
            &FindQuery::filtered(r#"{"stock": {"$lt": 10}}"#),
            0,
            10,
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(page.total, Some(1));
}

#[tokio::test]
async fn replaces_a_document_keeping_its_types() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };
    // Arrange
    let original = texts(&session, &scratch.collection).await.remove(0);
    let edited = original.replace("lamp", "desk lamp");

    // Act
    session
        .replace(&scratch.collection, &original, &edited)
        .await
        .unwrap();

    // Assert
    assert_eq!(texts(&session, &scratch.collection).await, [edited]);
}

#[tokio::test]
async fn refuses_to_replace_a_document_changed_since_it_was_found() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };
    // Arrange
    let original = texts(&session, &scratch.collection).await.remove(0);
    let first = original.replace("lamp", "first");
    session
        .replace(&scratch.collection, &original, &first)
        .await
        .unwrap();

    // Act
    let late = session
        .replace(
            &scratch.collection,
            &original,
            &original.replace("lamp", "late"),
        )
        .await;

    // Assert
    assert!(late.is_err());
}

#[tokio::test]
async fn deletes_a_document() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };
    // Arrange
    let original = texts(&session, &scratch.collection).await.remove(0);

    // Act
    session
        .delete(&scratch.collection, &original)
        .await
        .unwrap();

    // Assert
    assert!(texts(&session, &scratch.collection).await.is_empty());
}

/// The error of each write, tried on a session that was opened for `profile`.
async fn refused_writes(
    session: &MongoSession,
    collection: &CollectionRef,
) -> Vec<Option<ErrorKind>> {
    let original = texts(session, collection).await.remove(0);
    let kind = |result: Result<(), DbError>| result.err().map(|e| e.kind);
    vec![
        kind(session.insert(collection, r#"{"_id": 9}"#).await),
        kind(session.replace(collection, &original, &original).await),
        kind(session.delete(collection, &original).await),
    ]
}

#[tokio::test]
async fn refuses_every_write_on_a_read_only_connection() {
    let Some((scratch, _)) = scratch().await else {
        return;
    };
    // Arrange
    let session = open(Environment::Development, true).await;

    // Act
    let refused = refused_writes(&session, &scratch.collection).await;

    // Assert
    assert_eq!(refused, [Some(ErrorKind::ReadOnly); 3]);
}

#[tokio::test]
async fn refuses_every_write_on_production_until_writing_is_enabled() {
    let Some((scratch, _)) = scratch().await else {
        return;
    };
    // Arrange
    let session = open(Environment::Production, false).await;

    // Act
    let refused = refused_writes(&session, &scratch.collection).await;

    // Assert
    assert_eq!(refused, [Some(ErrorKind::ReadOnly); 3]);
}

#[tokio::test]
async fn writes_on_production_once_writing_is_enabled() {
    let Some((scratch, _)) = scratch().await else {
        return;
    };
    // Arrange
    let session = open(Environment::Production, false).await;
    session.set_writable(true).await.unwrap();

    // Act
    let result = session.insert(&scratch.collection, r#"{"_id": 9}"#).await;

    // Assert
    assert!(result.is_ok());
}

#[tokio::test]
async fn never_enables_writing_on_a_read_only_connection() {
    if !server_answers() {
        return;
    }
    // Arrange
    let session = open(Environment::Development, true).await;

    // Act
    let result = session.set_writable(true).await;

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn refuses_to_write_a_system_collection() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };
    // Arrange
    let views = CollectionRef {
        database: scratch.database.clone(),
        name: "system.views".into(),
    };

    // Act
    let result = session.insert(&views, "{}").await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn lists_collections_views_and_indexes() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };
    // Arrange
    direct()
        .await
        .database(&scratch.database)
        .run_command(
            mongodb::bson::doc! { "create": "in_stock", "viewOn": "products", "pipeline": [] },
        )
        .await
        .unwrap();
    let folder = |kind: &str| NodeRef {
        kind: kind.into(),
        database: Some(scratch.database.clone()),
        ..Default::default()
    };

    // Act
    let mut labels = Vec::new();
    for kind in ["collections", "views", "indexes"] {
        let nodes = session.children(&folder(kind)).await.unwrap();
        labels.push(nodes.into_iter().map(|n| n.label).collect::<Vec<_>>());
    }

    // Assert
    assert_eq!(
        labels,
        [vec!["products"], vec!["in_stock"], vec!["products._id_"]]
    );
}

#[tokio::test]
async fn lists_the_users() {
    if !server_answers() {
        return;
    }
    // Arrange
    let session = open(Environment::Development, false).await;
    let users = NodeRef {
        kind: "users".into(),
        ..Default::default()
    };

    // Act
    let nodes = session.children(&users).await.unwrap();

    // Assert
    assert!(nodes.iter().any(|n| n.label == "teiu@admin"));
}

#[tokio::test]
async fn connects_with_a_connection_string() {
    if !server_answers() {
        return;
    }
    // Arrange
    let mut profile = profile(Environment::Development, false);
    profile.user = String::new();
    profile.mongo = Some(Mongo {
        connection_string: true,
        ..Default::default()
    });
    let string = "mongodb://teiu:teiu@127.0.0.1:57017/?directConnection=true";

    // Act
    let session = MongoSession::connect(profile, string.into()).await;

    // Assert
    assert!(session.is_ok());
}

#[tokio::test]
async fn leaves_a_wrong_password_out_of_the_error() {
    if !server_answers() {
        return;
    }
    // Act
    let result = MongoSession::connect(
        profile(Environment::Development, false),
        "not-the-password".into(),
    )
    .await;

    // Assert
    let error = result.err().unwrap();
    assert!(!format!("{error:?}").contains("not-the-password"));
}

#[tokio::test]
async fn refuses_sql() {
    if !server_answers() {
        return;
    }
    // Arrange
    let session = open(Environment::Development, false).await;

    // Act
    let result = session.execute("DROP TABLE products", 1, &mut |_| {}).await;

    // Assert
    assert!(result.is_err());
}

#[path = "mongodb/parity.rs"]
mod parity;
