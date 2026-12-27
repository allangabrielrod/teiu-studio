use serde_json::json;

use super::*;

fn folder(name: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("teiu-session-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

#[test]
fn gives_back_what_was_written() {
    // Arrange
    let folder = folder("back");
    let key = Identity::generate();
    write(&folder, &key, &json!({ "tabId": 2 })).unwrap();

    // Act
    let session = take(&folder, || Ok(key)).unwrap();

    // Assert
    assert_eq!(session, Some(json!({ "tabId": 2 })));
}

#[test]
fn gives_it_back_only_once() {
    // Arrange
    let folder = folder("once");
    let key = Identity::generate();
    write(&folder, &key, &json!({ "tabId": 2 })).unwrap();
    take(&folder, || Ok(key.clone())).unwrap();

    // Act
    let session = take(&folder, || Ok(key)).unwrap();

    // Assert
    assert_eq!(session, None);
}

#[test]
fn writes_nothing_that_can_be_read_without_the_key() {
    // Arrange
    let folder = folder("sealed");
    let session = json!({ "tabs": [{ "sql": "CREATE USER app PASSWORD 's3cret'" }] });

    // Act
    write(&folder, &Identity::generate(), &session).unwrap();

    // Assert
    let written = std::fs::read(folder.join(FILE)).unwrap();
    assert!(!String::from_utf8_lossy(&written).contains("s3cret"));
}

#[test]
fn keeps_the_file_when_the_key_cannot_be_read() {
    // Arrange
    let folder = folder("denied");
    write(&folder, &Identity::generate(), &json!({ "tabId": 2 })).unwrap();

    // Act
    let _ = take(&folder, || Err(DbError::other("denied")));

    // Assert
    assert!(folder.join(FILE).exists());
}

#[test]
fn asks_for_no_key_when_nothing_was_kept() {
    // Arrange
    let folder = folder("nothing");

    // Act
    let session = take(&folder, || panic!("asked for the key"));

    // Assert
    assert_eq!(session.unwrap(), None);
}

#[test]
fn reads_the_plain_file_of_the_version_before() {
    // Arrange
    let folder = folder("plain");
    std::fs::write(folder.join(PLAIN_FILE), r#"{ "tabId": 2 }"#).unwrap();

    // Act
    let session = take(&folder, || Ok(Identity::generate())).unwrap();

    // Assert
    assert_eq!(session, Some(json!({ "tabId": 2 })));
}

#[test]
fn removes_the_plain_file_once_read() {
    // Arrange
    let folder = folder("plain-gone");
    std::fs::write(folder.join(PLAIN_FILE), r#"{ "tabId": 2 }"#).unwrap();

    // Act
    take(&folder, || Ok(Identity::generate())).unwrap();

    // Assert
    assert!(!folder.join(PLAIN_FILE).exists());
}
