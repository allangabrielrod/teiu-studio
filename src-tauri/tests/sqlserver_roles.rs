//! The users and permissions screen against the SQL Server server of
//! `dev/docker-compose.yml`. Every user, role and table made here has a name of its
//! own and is deleted again; no other account is changed.

use std::collections::BTreeMap;

use teiu_studio_lib::drivers::roles::{
    ChangeRequest, Privilege, PrivilegeEdit, Review, Role, RoleEdit, Secret,
};
use teiu_studio_lib::drivers::sqlserver::SqlServerSession;
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, ErrorKind, Profile, Result, Session, SslMode,
};

const PASSWORD: &str = "Teiu-s3cret-Passw0rd";

fn profile() -> Profile {
    Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        engine: Engine::SqlServer,
        host: "127.0.0.1".into(),
        port: 51433,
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

async fn connect(profile: Profile) -> SqlServerSession {
    SqlServerSession::connect(profile, "teiu".into())
        .await
        .expect("is the compose database up?")
}

async fn sign_in(user: &str) -> Result<SqlServerSession> {
    let profile = Profile {
        user: login_of(user),
        database: SIGN_IN_DATABASE.into(),
        ..profile()
    };
    SqlServerSession::connect(profile, PASSWORD.into()).await
}

fn unique(prefix: &str) -> String {
    format!(
        "{prefix}_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    )
}

const SCHEMA: &str = "dbo";
const SIGN_IN_DATABASE: &str = "shop_dev";
/// The login of the connection, which is a server principal.
const OWN: &str = "\u{1}teiu";
const HEIR: &str = "dbo";

fn user_name() -> String {
    unique("tu")
}

fn role_name() -> String {
    unique("tr")
}

fn login_of(user: &str) -> String {
    user.to_owned()
}

fn login(name: &str) -> String {
    format!("\u{1}{name}")
}

/// A login, and its user in the database.
fn new_user(name: &str) -> Vec<RoleEdit> {
    vec![
        RoleEdit {
            create: true,
            login_name: Some(login(name)),
            ..edit(name)
        },
        RoleEdit {
            create: true,
            server: true,
            password: Some(Secret::new(PASSWORD)),
            ..edit(&login(name))
        },
    ]
}

fn cleanup<'a>(user: &'a str, readers: &'a str) -> Vec<&'a str> {
    let server: &'a str = Box::leak(login(user).into_boxed_str());
    vec![user, readers, server]
}

async fn table(session: &SqlServerSession) -> String {
    let name = unique("tt");
    run(
        session,
        &format!("CREATE TABLE {name} (id int, note varchar(20))"),
    )
    .await;
    name
}

fn column_denial(table: &str, role: &str) -> String {
    format!("DENY UPDATE ON dbo.{table} (note) TO {role}")
}

async fn column_grants(session: &SqlServerSession, table: &str) -> usize {
    let mut found = 0;
    let sql = format!(
        "SELECT 1 FROM sys.database_permissions WHERE major_id = OBJECT_ID(N'dbo.{table}') AND minor_id > 0"
    );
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
async fn preview(session: &SqlServerSession, edits: Vec<RoleEdit>) -> Result<Review> {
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

async fn apply(session: &SqlServerSession, review: &Review, typed: Option<&str>) -> Result<String> {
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

async fn change(session: &SqlServerSession, edits: Vec<RoleEdit>) -> Result<String> {
    let review = preview(session, edits).await?;
    apply(session, &review, None).await
}

async fn role(session: &SqlServerSession, name: &str) -> Option<Role> {
    let found = session.roles().unwrap().list().await.unwrap();
    found.roles.into_iter().find(|r| r.name == name)
}

async fn held(session: &SqlServerSession, name: &str, table: &str) -> Vec<Privilege> {
    let found = session.roles().unwrap().privileges(SCHEMA).await.unwrap();
    found
        .grants
        .into_iter()
        .filter(|g| g.role.as_deref() == Some(name) && g.table == table)
        .map(|g| g.privilege)
        .collect()
}

async fn run(session: &SqlServerSession, sql: &str) {
    session.execute(sql, 100, &mut |_| {}).await.unwrap();
}

/// Deletes what a test made, in the order given, whatever is left of it.
async fn remove(session: &SqlServerSession, names: &[&str]) {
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
async fn keeps_a_column_denial_when_granting_on_the_table() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(profile()).await;
    let (readers, table) = (role_name(), table(&session).await);
    change(&session, vec![group(&readers)]).await.unwrap();
    run(&session, &column_denial(&table, &readers)).await;
    let mut grant = edit(&readers);
    grant.privileges = vec![on(&table, Privilege::Update, true)];

    // Act
    change(&session, vec![grant]).await.unwrap();
    let held = held(&session, &readers, &table).await;
    let columns = column_grants(&session, &table).await;

    // Cleanup
    remove(&session, &[&readers]).await;
    run(&session, &format!("DROP TABLE {table}")).await;

    // Assert
    assert_eq!(held, [Privilege::Update]);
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
async fn second_fails(session: &SqlServerSession, first: &str, second: &str) -> DbError {
    let review = preview(session, vec![group(first), group(second)])
        .await
        .unwrap();
    let other = connect(profile()).await;
    change(&other, vec![group(second)]).await.unwrap();
    apply(session, &review, None).await.unwrap_err()
}

#[tokio::test]
async fn applies_nothing_when_a_statement_fails() {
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
    assert!(!error.values.partial);
    assert!(!kept);
}

#[tokio::test]
async fn changes_the_attributes_of_an_account() {
    // Arrange
    let _turn = TURN.lock().await;
    let session = connect(profile()).await;
    let user = user_name();
    change(&session, new_user(&user)).await.unwrap();
    let mut change_it = edit(&login(&user));
    change_it.login = Some(false);
    change_it.add_groups = vec![login("dbcreator")];

    // Act
    change(&session, vec![change_it]).await.unwrap();
    let found = role(&session, &login(&user)).await.unwrap();
    let memberships = session.roles().unwrap().list().await.unwrap().memberships;

    // Cleanup
    remove(&session, &cleanup(&user, "")).await;

    // Assert
    assert!(!found.login);
    assert!(
        memberships
            .iter()
            .any(|m| m.group == login("dbcreator") && m.member == login(&user))
    );
}
