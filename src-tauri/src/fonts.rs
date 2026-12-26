//! The fonts installed on this computer, for the editor font of Settings.

use std::collections::BTreeSet;

/// The names a code editor can offer: monospaced families, once each, but for those the
/// system hides, whose names start with a dot.
fn offered(faces: impl IntoIterator<Item = (String, bool)>) -> Vec<String> {
    let names: BTreeSet<String> = faces
        .into_iter()
        .filter(|(name, monospaced)| *monospaced && !name.starts_with('.'))
        .map(|(name, _)| name)
        .collect();
    names.into_iter().collect()
}

/// Reading every font file takes a while, so not on the main thread.
#[tauri::command]
pub async fn installed_fonts() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut fonts = fontdb::Database::new();
        fonts.load_system_fonts();
        // The first family name is the English one, which style sheets know.
        offered(fonts.faces().filter_map(|face| {
            let (name, _) = face.families.first()?;
            Some((name.clone(), face.monospaced))
        }))
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faces(list: &[(&str, bool)]) -> Vec<(String, bool)> {
        list.iter()
            .map(|(name, mono)| (name.to_string(), *mono))
            .collect()
    }

    #[test]
    fn offers_only_monospaced_families() {
        // Arrange
        let found = faces(&[("Menlo", true), ("Arial", false)]);

        // Act
        let names = offered(found);

        // Assert
        assert_eq!(names, ["Menlo"]);
    }

    #[test]
    fn offers_a_family_once_in_alphabetical_order() {
        // Arrange
        let found = faces(&[("Monaco", true), ("Menlo", true), ("Menlo", true)]);

        // Act
        let names = offered(found);

        // Assert
        assert_eq!(names, ["Menlo", "Monaco"]);
    }

    #[test]
    fn leaves_out_the_fonts_the_system_hides() {
        // Arrange
        let found = faces(&[(".SF NS Mono", true)]);

        // Act
        let names = offered(found);

        // Assert
        assert!(names.is_empty());
    }
}
