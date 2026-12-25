//! Sort and projection, explain, structure and indexes, profiler, import and
//! export, backup and restore.

use mongodb::bson::{Document, doc};
use teiu_studio_lib::backup::{Backups, Contents, Job, Restore, Target, back_up, restore};
use teiu_studio_lib::drivers::StatsSnapshot;
use teiu_studio_lib::drivers::documents::{CollectionRef, DocumentStore, FindQuery};
use teiu_studio_lib::export::{ExportOptions, ExportSource, Format as ExportFormat, export};
use teiu_studio_lib::import::Format;
use tokio::sync::watch;

use super::*;

fn going() -> watch::Receiver<bool> {
    watch::channel(false).1
}

async fn add(collection: &CollectionRef, documents: Vec<Document>) {
    direct()
        .await
        .database(&collection.database)
        .collection::<Document>(&collection.name)
        .insert_many(documents)
        .await
        .unwrap();
}

async fn count(database: &str, name: &str) -> u64 {
    direct()
        .await
        .database(database)
        .collection::<Document>(name)
        .count_documents(doc! {})
        .await
        .unwrap()
}

#[tokio::test]
async fn returns_documents_in_the_order_and_shape_asked() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Arrange
    add(
        &scratch.collection,
        vec![doc! { "_id": 2, "name": "pen", "stock": 9 }],
    )
    .await;
    let query = FindQuery {
        sort: r#"{"stock": -1}"#.into(),
        projection: r#"{"name": 1, "_id": 0}"#.into(),
        ..FindQuery::default()
    };

    // Act
    let page = session
        .find(&scratch.collection, &query, 0, 10)
        .await
        .unwrap();

    // Assert
    let texts: Vec<_> = page.documents.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(
        texts,
        ["{\n  \"name\": \"pen\"\n}", "{\n  \"name\": \"lamp\"\n}"]
    );
}

#[tokio::test]
async fn does_not_offer_to_edit_part_of_a_document() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Arrange
    let query = FindQuery {
        projection: r#"{"name": 1}"#.into(),
        ..FindQuery::default()
    };

    // Act
    let page = session
        .find(&scratch.collection, &query, 0, 10)
        .await
        .unwrap();

    // Assert
    assert!(!page.documents[0].editable);
}

#[tokio::test]
async fn explains_how_a_find_reads_the_collection() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Act
    let plan = session
        .explain_documents(
            &scratch.collection,
            &FindQuery::filtered(r#"{"name": "lamp"}"#),
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(plan["executionStats"]["totalDocsExamined"], 1);
}

#[tokio::test]
async fn samples_the_fields_of_a_collection() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Act
    let structure = session.structure(&scratch.collection).await.unwrap();

    // Assert
    let paths: Vec<_> = structure.fields.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["_id", "name", "stock"]);
}

#[tokio::test]
async fn creates_an_index() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Act
    session
        .create_index(&scratch.collection, r#"{"name": 1}"#, true)
        .await
        .unwrap();

    // Assert
    let structure = session.structure(&scratch.collection).await.unwrap();
    assert!(
        structure
            .indexes
            .iter()
            .any(|i| i.name == "name_1" && i.unique)
    );
}

#[tokio::test]
async fn drops_an_index() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Arrange
    session
        .create_index(&scratch.collection, r#"{"name": 1}"#, false)
        .await
        .unwrap();

    // Act
    session
        .drop_index(&scratch.collection, "name_1")
        .await
        .unwrap();

    // Assert
    let structure = session.structure(&scratch.collection).await.unwrap();
    assert_eq!(structure.indexes.len(), 1);
}

#[tokio::test]
async fn creates_no_index_on_a_read_only_connection() {
    let Some((scratch, _)) = scratch().await else {
        return;
    };

    // Arrange
    let session = open(Environment::Development, true).await;

    // Act
    let result = session
        .create_index(&scratch.collection, r#"{"name": 1}"#, false)
        .await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn does_not_change_the_profiler_on_production_before_writing_is_enabled() {
    let Some((scratch, _)) = scratch().await else {
        return;
    };

    // Arrange
    let session = open(Environment::Production, false).await;

    // Act
    let result = session.set_profiling_level(&scratch.database, 2).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn profiles_the_finds_of_a_database() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Arrange
    session
        .set_profiling_level(&scratch.database, 2)
        .await
        .unwrap();
    session
        .find(
            &scratch.collection,
            &FindQuery::filtered(r#"{"name": "lamp"}"#),
            0,
            5,
        )
        .await
        .unwrap();

    // Act
    let stats = session.statistics(&scratch.database).await.unwrap();

    // Assert
    session
        .set_profiling_level(&scratch.database, 0)
        .await
        .unwrap();
    let StatsSnapshot::Ready { statements, .. } = stats else {
        panic!("{stats:?}");
    };
    assert!(statements.iter().any(|s| s.query.starts_with("find ")));
}

#[tokio::test]
async fn says_that_the_profiler_is_off() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Act
    let stats = session.statistics(&scratch.database).await.unwrap();

    // Assert
    assert!(matches!(stats, StatsSnapshot::ProfilerOff), "{stats:?}");
}

#[tokio::test]
async fn imports_a_json_file() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Act
    session
        .add_from_file(
            &scratch.collection,
            Format::Json,
            r#"[{"_id": 2}, {"_id": 3}]"#,
            going(),
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(count(&scratch.database, "products").await, 3);
}

#[tokio::test]
async fn says_that_part_of_a_failed_import_stays() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Act
    let result = session
        .add_from_file(
            &scratch.collection,
            Format::Json,
            r#"[{"_id": 2}, {"_id": 1}]"#,
            going(),
        )
        .await;

    // Assert
    assert!(result.unwrap_err().values.partial);
}

#[tokio::test]
async fn imports_nothing_on_a_read_only_connection() {
    let Some((scratch, _)) = scratch().await else {
        return;
    };

    // Arrange
    let session = open(Environment::Development, true).await;

    // Act
    let result = session
        .add_from_file(
            &scratch.collection,
            Format::Json,
            r#"[{"_id": 2}]"#,
            going(),
        )
        .await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn reads_back_what_it_exported_as_csv() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Arrange
    add(
        &scratch.collection,
        vec![doc! { "_id": 2, "code": "007", "n": "12", "tags": ["a"] }],
    )
    .await;
    let file = std::env::temp_dir().join(format!("teiu-{}.csv", uuid::Uuid::new_v4()));
    let copy = CollectionRef {
        database: scratch.database.clone(),
        name: "copy".into(),
    };
    direct()
        .await
        .database(&copy.database)
        .create_collection(&copy.name)
        .await
        .unwrap();
    let shared = std::sync::Arc::new(open(Environment::Development, false).await);
    export(
        &file,
        ExportSource::Documents {
            collection: scratch.collection.clone(),
            query: FindQuery::default(),
        },
        ExportOptions {
            format: ExportFormat::Csv,
            column_names: true,
            guard_formulas: false,
            engine: Engine::MongoDb,
        },
        Some(shared),
        going(),
    )
    .await
    .unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::remove_file(&file).unwrap();

    // Act
    session
        .add_from_file(&copy, Format::Csv, &text, going())
        .await
        .unwrap();

    // Assert
    assert_eq!(
        texts(&session, &copy).await,
        texts(&session, &scratch.collection).await
    );
}

/// The tools of the sample database's container.
fn tools() -> Vec<std::path::PathBuf> {
    vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../dev/mongo-tools")]
}

struct Folder(std::path::PathBuf);

impl Folder {
    fn backups(&self) -> Backups {
        Backups::new(self.0.clone(), self.0.join("files"))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn folder() -> Folder {
    let path = std::env::temp_dir().join(format!("teiu-mongo-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&path).unwrap();
    Folder(path)
}

/// Backs up the scratch database with the container's tools.
async fn backed_up(
    folder: &Folder,
    session: &MongoSession,
    database: &str,
    compress: bool,
    encryption: Option<&str>,
) -> teiu_studio_lib::backup::Backup {
    back_up(
        &folder.backups(),
        session,
        Job {
            profile: &profile(Environment::Development, false),
            password: "teiu",
            database,
            contents: Contents::Full,
            compress,
            encryption,
            scheduled: false,
        },
        &tools(),
        going(),
    )
    .await
    .unwrap()
}

async fn restored(
    session: &MongoSession,
    file: &str,
    encryption: Option<&str>,
    target: Target,
) -> teiu_studio_lib::drivers::Result<()> {
    restore(
        session,
        Restore {
            profile: &profile(Environment::Development, false),
            password: "teiu",
            file: std::path::Path::new(file),
            encryption,
            target: &target,
        },
        &tools(),
        going(),
    )
    .await
}

#[tokio::test]
async fn checks_the_backup_it_wrote() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Arrange
    let folder = folder();

    // Act
    let backup = backed_up(&folder, &session, &scratch.database, false, None).await;

    // Assert
    assert_eq!(backup.check, teiu_studio_lib::backup::Check::Verified);
}

#[tokio::test]
async fn restores_an_encrypted_compressed_backup_into_a_new_database() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Arrange
    let folder = folder();
    let backup = backed_up(&folder, &session, &scratch.database, true, Some("secret")).await;
    let copy = Scratch {
        database: format!("test_{}", uuid::Uuid::new_v4().simple()),
        collection: scratch.collection.clone(),
    };

    // Act
    restored(
        &session,
        &backup.path,
        Some("secret"),
        Target::New {
            database: copy.database.clone(),
        },
    )
    .await
    .unwrap();

    // Assert
    assert_eq!(count(&copy.database, "products").await, 1);
}

#[tokio::test]
async fn replaces_the_collections_of_a_database() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Arrange
    let folder = folder();
    let backup = backed_up(&folder, &session, &scratch.database, false, None).await;
    add(&scratch.collection, vec![doc! { "_id": 2 }]).await;

    // Act
    restored(
        &session,
        &backup.path,
        None,
        Target::Replace {
            database: scratch.database.clone(),
            confirmation: Some("catalog".into()),
        },
    )
    .await
    .unwrap();

    // Assert
    assert_eq!(count(&scratch.database, "products").await, 1);
}

#[tokio::test]
async fn does_not_restore_over_a_database_without_a_confirmation() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Act
    let result = restored(
        &session,
        "missing",
        None,
        Target::Replace {
            database: scratch.database.clone(),
            confirmation: None,
        },
    )
    .await;

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "Confirm before replacing a database"
    );
}

#[tokio::test]
async fn does_not_restore_into_a_database_that_exists_as_new() {
    let Some((scratch, session)) = scratch().await else {
        return;
    };

    // Arrange
    let folder = folder();
    let backup = backed_up(&folder, &session, &scratch.database, false, None).await;

    // Act
    let result = restored(
        &session,
        &backup.path,
        None,
        Target::New {
            database: scratch.database.clone(),
        },
    )
    .await;

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "The database {0} already exists"
    );
}
