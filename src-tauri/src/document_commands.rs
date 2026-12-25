//! The commands of the documents screen.

use tauri::State;

use crate::commands::{AppState, Sent};
use crate::drivers::documents::{
    CollectionRef, CollectionStructure, DocumentPage, DocumentStore, FindQuery,
};
use crate::drivers::{DbError, Result, Session, StatsSnapshot};

/// The most documents one find returns.
const PAGE: u32 = 100;

fn store(session: &dyn Session) -> Result<&dyn DocumentStore> {
    session
        .documents()
        .ok_or_else(|| DbError::other("{0} does not store documents").arg(session.engine().name()))
}

/// A query that cannot be read is refused before anything is sent, so it is not
/// recorded either.
fn sent(collection: &CollectionRef, query: &FindQuery) -> Result<Sent> {
    query.parse()?;
    Ok(Sent::now(&query.text(collection)))
}

/// `record` is set for a find the user asked for, not for turning a page.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn find_documents(
    state: State<'_, AppState>,
    id: String,
    collection: CollectionRef,
    query: FindQuery,
    skip: u64,
    limit: u32,
    timeout: Option<u32>,
    record: bool,
) -> Result<DocumentPage> {
    let session = state.session(&id).await?;
    session.set_query_timeout(timeout).await?;
    let store = store(session.as_ref())?;
    let name = state.store.get(&id)?.name;
    let sent = record.then(|| sent(&collection, &query)).transpose()?;
    let result = store
        .find(&collection, &query, skip, limit.clamp(1, PAGE))
        .await;
    state.remember(&id, name, sent, &result);
    result
}

#[tauri::command]
pub async fn explain_documents(
    state: State<'_, AppState>,
    id: String,
    collection: CollectionRef,
    query: FindQuery,
    timeout: Option<u32>,
) -> Result<serde_json::Value> {
    let session = state.session(&id).await?;
    session.set_query_timeout(timeout).await?;
    let store = store(session.as_ref())?;
    let name = state.store.get(&id)?.name;
    let sent = sent(&collection, &query)?;
    let result = store.explain_documents(&collection, &query).await;
    state.remember(&id, name, Some(sent), &result);
    result
}

#[tauri::command]
pub async fn collection_structure(
    state: State<'_, AppState>,
    id: String,
    collection: CollectionRef,
    timeout: Option<u32>,
) -> Result<CollectionStructure> {
    let session = state.session(&id).await?;
    session.set_query_timeout(timeout).await?;
    store(session.as_ref())?.structure(&collection).await
}

#[tauri::command]
pub async fn create_index(
    state: State<'_, AppState>,
    id: String,
    collection: CollectionRef,
    keys: String,
    unique: bool,
) -> Result<()> {
    let session = state.session(&id).await?;
    store(session.as_ref())?
        .create_index(&collection, &keys, unique)
        .await
}

#[tauri::command]
pub async fn drop_index(
    state: State<'_, AppState>,
    id: String,
    collection: CollectionRef,
    name: String,
    confirmed: bool,
) -> Result<()> {
    confirmed_by_user(confirmed)?;
    let session = state.session(&id).await?;
    store(session.as_ref())?
        .drop_index(&collection, &name)
        .await
}

#[tauri::command]
pub async fn document_statistics(
    state: State<'_, AppState>,
    id: String,
    database: String,
) -> Result<StatsSnapshot> {
    let session = state.session(&id).await?;
    store(session.as_ref())?.statistics(&database).await
}

#[tauri::command]
pub async fn profiling_level(
    state: State<'_, AppState>,
    id: String,
    database: String,
) -> Result<i32> {
    let session = state.session(&id).await?;
    store(session.as_ref())?.profiling_level(&database).await
}

/// The level changes what the server does for every client, so it is confirmed.
#[tauri::command]
pub async fn set_profiling_level(
    state: State<'_, AppState>,
    id: String,
    database: String,
    level: i32,
    confirmed: bool,
) -> Result<()> {
    if !confirmed {
        return Err(DbError::other("Confirm the change first"));
    }
    let session = state.session(&id).await?;
    store(session.as_ref())?
        .set_profiling_level(&database, level)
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
