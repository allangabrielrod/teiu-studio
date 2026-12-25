//! The commands of the documents screen.

use tauri::State;

use crate::commands::AppState;
use crate::drivers::documents::{CollectionRef, DocumentPage, DocumentStore};
use crate::drivers::{DbError, Result, Session};

/// The most documents one find returns.
const PAGE: u32 = 100;

fn store(session: &dyn Session) -> Result<&dyn DocumentStore> {
    session
        .documents()
        .ok_or_else(|| DbError::other("{0} does not store documents").arg(session.engine().name()))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn find_documents(
    state: State<'_, AppState>,
    id: String,
    collection: CollectionRef,
    filter: String,
    skip: u64,
    limit: u32,
    timeout: Option<u32>,
) -> Result<DocumentPage> {
    let session = state.session(&id).await?;
    session.set_query_timeout(timeout).await?;
    store(session.as_ref())?
        .find(&collection, &filter, skip, limit.clamp(1, PAGE))
        .await
}

#[tauri::command]
pub async fn insert_document(
    state: State<'_, AppState>,
    id: String,
    collection: CollectionRef,
    text: String,
) -> Result<()> {
    let session = state.session(&id).await?;
    store(session.as_ref())?.insert(&collection, &text).await
}

#[tauri::command]
pub async fn replace_document(
    state: State<'_, AppState>,
    id: String,
    collection: CollectionRef,
    original: String,
    text: String,
) -> Result<()> {
    let session = state.session(&id).await?;
    store(session.as_ref())?
        .replace(&collection, &original, &text)
        .await
}

/// Deleting is destructive, so it runs only once the user confirmed it.
fn confirmed_by_user(confirmed: bool) -> Result<()> {
    if confirmed {
        Ok(())
    } else {
        Err(DbError::other("Confirm the deletion first"))
    }
}

#[tauri::command]
pub async fn delete_document(
    state: State<'_, AppState>,
    id: String,
    collection: CollectionRef,
    original: String,
    confirmed: bool,
) -> Result<()> {
    confirmed_by_user(confirmed)?;
    let session = state.session(&id).await?;
    store(session.as_ref())?
        .delete(&collection, &original)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_to_delete_without_a_confirmation() {
        // Act
        let result = confirmed_by_user(false);

        // Assert
        assert!(result.is_err());
    }
}
