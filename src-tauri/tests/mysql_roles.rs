//! The users and permissions screen against the MySQL server of
//! `dev/docker-compose.yml`. Every user, role and table made here has a name of its
//! own and is deleted again; no other account is changed.

use std::collections::BTreeMap;

use teiu_studio_lib::drivers::mysql::MySqlSession;
use teiu_studio_lib::drivers::roles::{
    ChangeRequest, Privilege, PrivilegeEdit, Review, Role, RoleEdit, Secret,
};
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, ErrorKind, Profile, Result, Session, SslMode,
};

const PASSWORD: &str = "Teiu-s3cret-Passw0rd";

fn profile() -> Profile {
    Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        engine: Engine::Mysql,
        host: "127.0.0.1".into(),
        port: 53306,
        database: "shop_dev".into(),
        user: "teiu".into(),
        ssl: SslMode::Prefer,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    }
}

async fn connect(profile: Profile) -> MySqlSession {
    MySqlSession::connect(profile, "teiu".into())
        .await
        .expect("is the compose database up?")
}

async fn sign_in(user: &str) -> Result<MySqlSession> {
    let profile = Profile {
        user: login_of(user),
        database: SIGN_IN_DATABASE.into(),
        ..profile()
    };
    MySqlSession::connect(profile, PASSWORD.into()).await
}

fn unique(prefix: &str) -> String {
    format!(
        "{prefix}_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    )
}

const SCHEMA: &str = "shop_dev";
const SIGN_IN_DATABASE: &str = "";
const OWN: &str = "teiu@%";
const HEIR: &str = "";

fn user_name() -> String {
    format!("{}@%", unique("tu"))
}

fn role_name() -> String {
    format!("{}@%", unique("tr"))
}

fn login_of(user: &str) -> String {
    user.trim_end_matches("@%").to_owned()
}

fn new_user(name: &str) -> Vec<RoleEdit> {
    vec![RoleEdit {
        create: true,
        password: Some(Secret::new(PASSWORD)),
        ..edit(name)
    }]
}

fn cleanup<'a>(user: &'a str, readers: &'a str) -> Vec<&'a str> {
    vec![user, readers]
}

async fn table(session: &MySqlSession) -> String {
    let name = unique("tt");
    run(
        session,
        &format!("CREATE TABLE {name} (id int, note varchar(20))"),
    )
    .await;
    name
}

fn column_grant(table: &str, role: &str) -> String {
    format!(
        "GRANT UPDATE (note) ON shop_dev.{table} TO '{}'@'%'",
        login_of(role)
    )
}

async fn column_grants(session: &MySqlSession, table: &str) -> usize {
    let mut found = 0;
    let sql =
        format!("SELECT 1 FROM information_schema.column_privileges WHERE table_name = '{table}'");
    session
        .execute(&sql, 100, &mut |event| {
            if let teiu_studio_lib::drivers::QueryEvent::Rows { rows } = event {
                found += rows.len();
            }
        })
        .await
        .unwrap();
    found
}

/// The tests change the same schema and accounts list, which a review checks, so
/// they take turns.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
fn edit(name: &str) -> RoleEdit {
    RoleEdit {
        name: name.into(),
        ..RoleEdit::default()
    }
}

fn group(name: &str) -> RoleEdit {
    RoleEdit {
        create: true,
        group: true,
        ..edit(name)
    }
}

fn on(table: &str, privilege: Privilege, grant: bool) -> PrivilegeEdit {
    PrivilegeEdit {
        schema: SCHEMA.into(),
        table: table.into(),
        privilege,
        grant,
    }
}

/// Reviews the edits against what the server has now.
async fn preview(session: &MySqlSession, edits: Vec<RoleEdit>) -> Result<Review> {
    let roles = session.roles().unwrap();
    let found = roles.list().await?;
    let privileges = roles.privileges(SCHEMA).await?;
    roles
        .preview(ChangeRequest {
            versions: found
                .roles
                .into_iter()
                .map(|r| (r.name, r.version))
                .collect(),
            schema_versions: BTreeMap::from([(SCHEMA.to_owned(), privileges.version)]),
            edits,
        })
        .await
}

async fn apply(session: &MySqlSession, review: &Review, typed: Option<&str>) -> Result<String> {
    let mut script = String::new();
    session
        .roles()
        .unwrap()
        .apply(review.token.as_deref().unwrap(), typed, &mut |sql| {
            script = sql.to_owned();
        })
        .await?;
    Ok(script)
}

async fn change(session: &MySqlSession, edits: Vec<RoleEdit>) -> Result<String> {
    let review = preview(session, edits).await?;
    apply(session, &review, None).await
}

async fn role(session: &MySqlSession, name: &str) -> Option<Role> {
    let found = session.roles().unwrap().list().await.unwrap();
    found.roles.into_iter().find(|r| r.name == name)
}

async fn held(session: &MySqlSession, name: &str, table: &str) -> Vec<Privilege> {
    let found = session.roles().unwrap().privileges(SCHEMA).await.unwrap();
    found
        .grants
        .into_iter()
        .filter(|g| g.role.as_deref() == Some(name) && g.table == table)
        .map(|g| g.privilege)
        .collect()
}

async fn run(session: &MySqlSession, sql: &str) {
    session.execute(sql, 100, &mut |_| {}).await.unwrap();
}

/// Deletes what a test made, in the order given, whatever is left of it.
async fn remove(session: &MySqlSession, names: &[&str]) {
    for name in names {
        let roles = session.roles().unwrap();
        if role(session, name).await.is_some() {
            let review = roles.preview_drop(name, HEIR).await.unwrap();
            apply(session, &review, Some(name.trim_start_matches('\u{1}')))
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn grants_a_new_user_a_role_and_table_privileges() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(profile()).await;
    let (user, readers, table) = (user_name(), role_name(), table(&session).await);
    let mut new = new_user(&user);
    // The first edit is the user of the database.
    new[0].privileges = vec![on(&table, Privilege::Select, true)];
    new[0].add_groups = vec![readers.clone()];

    // Act
    change(&session, [vec![group(&readers)], new].concat())
        .await
        .unwrap();
    let found = session.roles().unwrap().list().await.unwrap();
    let held = held(&session, &user, &table).await;

    // Cleanup
    remove(&session, &cleanup(&user, &readers)).await;
    run(&session, &format!("DROP TABLE {table}")).await;

    // Assert
    assert_eq!(held, [Privilege::Select]);
    assert!(
        found
            .memberships
            .iter()
            .any(|m| m.group == readers && m.member == user && m.inherits)
    );
}

#[tokio::test]
async fn sets_a_password_the_new_account_signs_in_with() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(profile()).await;
    let user = user_name();
    change(&session, new_user(&user)).await.unwrap();

    // Act
    // Closed at once, so the account can be deleted again.
    let signed_in = sign_in(&user).await.map(drop);
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    // Cleanup
    remove(&session, &cleanup(&user, "")).await;

    // Assert
    assert!(signed_in.is_ok(), "{signed_in:?}");
}

#[tokio::test]
async fn never_shows_or_records_the_password() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(profile()).await;
    let user = user_name();

    // Act
    let review = preview(&session, new_user(&user)).await.unwrap();
    let sent = apply(&session, &review, None).await.unwrap();
    let shown = format!("{:?}{sent}", review.statements);

    // Cleanup
    remove(&session, &cleanup(&user, "")).await;

    // Assert
    assert!(!shown.contains(PASSWORD), "{shown}");
}

#[tokio::test]
async fn keeps_column_privileges_when_revoking_on_the_table() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(profile()).await;
    let (readers, table) = (role_name(), table(&session).await);
    let mut new = group(&readers);
    new.privileges = vec![on(&table, Privilege::Update, true)];
    change(&session, vec![new]).await.unwrap();
    run(&session, &column_grant(&table, &readers)).await;
    let mut revoke = edit(&readers);
    revoke.privileges = vec![on(&table, Privilege::Update, false)];

    // Act
    change(&session, vec![revoke]).await.unwrap();
    let held = held(&session, &readers, &table).await;
    let columns = column_grants(&session, &table).await;

    // Cleanup
    remove(&session, &[&readers]).await;
    run(&session, &format!("DROP TABLE {table}")).await;

    // Assert
    assert!(held.is_empty(), "{held:?}");
    assert_eq!(columns, 1);
}

#[tokio::test]
async fn refuses_to_apply_on_a_read_only_connection() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(Profile {
        read_only: true,
        ..profile()
    })
    .await;
    let readers = role_name();
    let review = preview(&session, vec![group(&readers)]).await.unwrap();

    // Act
    let refused = apply(&session, &review, None).await;

    // Assert
    assert_eq!(refused.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn refuses_to_apply_on_production_until_writing_is_enabled() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;
    let readers = role_name();
    let review = preview(&session, vec![group(&readers)]).await.unwrap();

    // Act
    let refused = apply(&session, &review, None).await;

    // Assert
    assert_eq!(refused.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn refuses_to_delete_the_account_of_the_connection() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(profile()).await;

    // Act
    let refused = session.roles().unwrap().preview_drop(OWN, HEIR).await;

    // Assert
    assert_eq!(
        refused.unwrap_err().message,
        "The account used by this connection cannot be deleted"
    );
}

#[tokio::test]
async fn deletes_only_after_the_name_is_typed() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(profile()).await;
    let readers = role_name();
    change(&session, vec![group(&readers)]).await.unwrap();
    let review = session
        .roles()
        .unwrap()
        .preview_drop(&readers, HEIR)
        .await
        .unwrap();

    // Act
    let refused = apply(&session, &review, Some("other")).await;
    let kept = role(&session, &readers).await.is_some();

    // Cleanup
    remove(&session, &[&readers]).await;

    // Assert
    assert!(refused.is_err());
    assert!(kept);
}

/// Two roles are reviewed, and the second is made by someone else before the first runs.
async fn second_fails(session: &MySqlSession, first: &str, second: &str) -> DbError {
    let review = preview(session, vec![group(first), group(second)])
        .await
        .unwrap();
    let other = connect(profile()).await;
    change(&other, vec![group(second)]).await.unwrap();
    apply(session, &review, None).await.unwrap_err()
}

#[tokio::test]
async fn says_what_stayed_applied_when_a_statement_fails() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(profile()).await;
    let (first, second) = (role_name(), role_name());

    // Act
    let error = second_fails(&session, &first, &second).await;
    let kept = role(&session, &first).await.is_some();

    // Cleanup
    remove(&session, &[&second, &first]).await;

    // Assert
    assert!(error.values.partial);
    assert_eq!(error.values.args, ["2", "2"]);
    assert!(kept);
}

#[tokio::test]
async fn changes_the_attributes_of_an_account() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(profile()).await;
    let user = user_name();
    change(&session, new_user(&user)).await.unwrap();
    let mut change_it = edit(&user);
    change_it.login = Some(false);
    change_it.connection_limit = Some(3);
    change_it.createrole = Some(true);

    // Act
    change(&session, vec![change_it]).await.unwrap();
    let found = role(&session, &user.clone()).await.unwrap();

    // Cleanup
    remove(&session, &cleanup(&user, "")).await;

    // Assert
    assert_eq!(
        (found.login, found.connection_limit, found.createrole),
        (false, 3, true)
    );
}
