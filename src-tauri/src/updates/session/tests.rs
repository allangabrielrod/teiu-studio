use serde_json::json;

use super::*;

fn folder(name: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("teiu-session-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

#[test]
fn gives_back_what_was_written() {
    // Arrange
    let folder = folder("back");
    write(&folder, &json!({ "tabId": 2 })).unwrap();

    // Act
    let session = take(&folder);

    // Assert
    assert_eq!(session, Some(json!({ "tabId": 2 })));
}

#[test]
fn gives_it_back_only_once() {
    // Arrange
    let folder = folder("once");
    write(&folder, &json!({ "tabId": 2 })).unwrap();
    take(&folder);

    // Act
    let session = take(&folder);

    // Assert
    assert_eq!(session, None);
}
