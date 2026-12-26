//! The users and permissions screen. The interface sends edits, reads back the
//! statements and accepts them by their token: it never sends SQL to run.

use tauri::State;

use crate::commands::{AppState, Sent};
use crate::drivers::roles::{ChangeRequest, Privileges, Review, RoleStore, Roles};
use crate::drivers::{DbError, Result, Session};

fn store(session: &dyn Session) -> Result<&dyn RoleStore> {
    session.roles().ok_or_else(|| {
        DbError::other("This is not available for {0} yet").arg(session.engine().name())
    })
}

#[tauri::command]
pub async fn list_roles(state: State<'_, AppState>, id: String) -> Result<Roles> {
    store(state.session(&id).await?.as_ref())?.list().await
}

#[tauri::command]
pub async fn role_privileges(
    state: State<'_, AppState>,
    id: String,
    schema: String,
) -> Result<Privileges> {
    let session = state.session(&id).await?;
    store(session.as_ref())?.privileges(&schema).await
}

#[tauri::command]
pub async fn preview_role_changes(
    state: State<'_, AppState>,
    id: String,
    request: ChangeRequest,
) -> Result<Review> {
    let session = state.session(&id).await?;
    store(session.as_ref())?.preview(request).await
}

#[tauri::command]
pub async fn preview_role_drop(
    state: State<'_, AppState>,
    id: String,
    name: String,
    heir: String,
) -> Result<Review> {
    let session = state.session(&id).await?;
    store(session.as_ref())?.preview_drop(&name, &heir).await
}

#[tauri::command]
pub async fn apply_role_changes(
    state: State<'_, AppState>,
    id: String,
    token: String,
    typed: Option<String>,
) -> Result<()> {
    apply_recorded(&state, &id, &token, typed.as_deref()).await
}

pub(crate) async fn apply_recorded(
    state: &AppState,
    id: &str,
    token: &str,
    typed: Option<&str>,
) -> Result<()> {
    let session = state.session(id).await?;
    let name = state.store.get(id)?.name;
    let mut sent = None;
    // The script arrives with its passwords masked. It arrives again, shorter, when an
    // engine that commits each statement stopped before the end.
    let result = store(session.as_ref())?
        .apply(token, typed, &mut |script| match &mut sent {
            Some(sent) => Sent::only(sent, script),
            None => sent = Some(Sent::now(script)),
        })
        .await;
    state.remember(id, name, sent, &result);
    result
}
