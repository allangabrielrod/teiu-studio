use super::*;
use crate::drivers::roles::{PrivilegeEdit, Secret};
use crate::drivers::{Engine, Environment, Profile, Session, SslMode};

const PASSWORD: &str = "s3cret-Passw0rd-x9";

fn role(name: &str, login: bool) -> RoleRow {
    RoleRow {
        role: Role {
            name: name.into(),
            login,
            superuser: false,
            createdb: false,
            createrole: false,
            replication: false,
            connection_limit: -1,
            valid_until: None,
            system: name.starts_with("pg_"),
            current: name == "admin",
            inherit: true,
            editable: true,
            password_editable: true,
            grantable: true,
            version: String::new(),
            group: !login,
            server: false,
            connect: false,
            mapped: None,
        },
        expires: String::new(),
    }
}

fn member(group: &str, member: &str, grantor: &str) -> MemberRow {
    MemberRow {
        group: group.into(),
        member: member.into(),
        grantor: grantor.into(),
        admin: false,
        inherits: true,
    }
}

fn server(version: i32) -> Snapshot {
    Snapshot {
        server: version,
        session_user: "admin".into(),
        current_user: "admin".into(),
        roles: vec![
            role("admin", true),
            role("app", true),
            role("readers", false),
            role("pg_monitor", false),
        ],
        members: vec![member("readers", "app", "admin")],
    }
}

fn edit(name: &str) -> RoleEdit {
    RoleEdit {
        name: name.into(),
        ..RoleEdit::default()
    }
}

fn new_role(name: &str, login: bool) -> RoleEdit {
    RoleEdit {
        create: true,
        login: Some(login),
        ..edit(name)
    }
}

fn with_password(mut edit: RoleEdit) -> RoleEdit {
    edit.password = Some(Secret::new(PASSWORD));
    edit
}

fn schemas(columns: Vec<ColumnGrant>) -> BTreeMap<String, SchemaGrants> {
    let grants = SchemaGrants {
        tables: vec![PrivilegeTable {
            name: "orders".into(),
            grantable: Privilege::ALL.to_vec(),
        }],
        grants: vec![],
        columns,
    };
    BTreeMap::from([("public".to_owned(), grants)])
}

fn on_orders(name: &str, privilege: Privilege, grant: bool) -> RoleEdit {
    RoleEdit {
        privileges: vec![PrivilegeEdit {
            schema: "public".into(),
            table: "orders".into(),
            privilege,
            grant,
        }],
        ..edit(name)
    }
}

fn planned(version: i32, edits: &[RoleEdit]) -> Result<Vec<Statement>> {
    plan(&server(version), &schemas(vec![]), edits).map(|(statements, _)| statements)
}

fn sql(statements: &[Statement]) -> Vec<&str> {
    statements.iter().map(|s| s.masked.as_str()).collect()
}

#[test]
fn sends_a_scram_verifier_in_place_of_the_password() {
    // Act
    let statements = planned(170_000, &[with_password(edit("app"))]).unwrap();

    // Assert
    assert!(statements[0].sql.contains("PASSWORD 'SCRAM-SHA-256$4096:"));
    assert!(!statements[0].sql.contains(PASSWORD));
}

#[test]
fn masks_the_password_in_what_is_shown() {
    // Act
    let statements = planned(170_000, &[with_password(edit("app"))]).unwrap();

    // Assert
    assert_eq!(
        sql(&statements),
        [r#"ALTER ROLE "app" PASSWORD '••••••••';"#]
    );
}

#[test]
fn never_prints_a_password() {
    // Act
    let printed = format!("{:?}", with_password(edit("app")));

    // Assert
    assert!(!printed.contains(PASSWORD));
}

#[test]
fn takes_the_verifier_out_of_a_server_error() {
    // Arrange
    let statement = planned(170_000, &[with_password(edit("app"))])
        .unwrap()
        .remove(0);
    let error = DbError::other(format!("ERROR: near {}", statement.sql));

    // Act
    let shown = serde_json::to_string(&hide(error, &statement)).unwrap();

    // Assert
    assert!(!shown.contains("SCRAM-SHA-256"));
}

#[test]
fn refuses_a_password_for_a_server_without_scram() {
    // Act
    let result = planned(90_600, &[with_password(edit("app"))]);

    // Assert
    assert!(result.is_err());
}

#[test]
fn refuses_a_password_for_a_group() {
    // Act
    let result = planned(170_000, &[with_password(edit("readers"))]);

    // Assert
    assert!(result.is_err());
}

#[test]
fn quotes_an_existing_name_that_needs_it() {
    // Arrange
    let mut found = server(170_000);
    found.roles.push(role(r#"Ana "A"; DROP ROLE x"#, true));
    let change = RoleEdit {
        createdb: Some(true),
        ..edit(r#"Ana "A"; DROP ROLE x"#)
    };

    // Act
    let (statements, _) = plan(&found, &schemas(vec![]), &[change]).unwrap();

    // Assert
    assert_eq!(
        sql(&statements),
        [r#"ALTER ROLE "Ana ""A""; DROP ROLE x" CREATEDB;"#]
    );
}

#[test]
fn refuses_an_uppercase_name_for_a_new_role() {
    // Act
    let result = planned(170_000, &[new_role("Maria", true)]);

    // Assert
    assert!(result.is_err());
}

#[test]
fn refuses_a_reserved_name_for_a_new_role() {
    // Act
    let result = planned(170_000, &[new_role("pg_maria", true)]);

    // Assert
    assert!(result.is_err());
}

#[test]
fn refuses_a_date_that_is_not_one() {
    // Arrange
    let change = RoleEdit {
        valid_until: Some("2030-01-01'; --".into()),
        ..edit("app")
    };

    // Act
    let result = planned(170_000, &[change]);

    // Assert
    assert!(result.is_err());
}

#[test]
fn creates_roles_before_granting_them() {
    // Arrange
    let mut app = edit("app");
    app.add_groups = vec!["writers".into()];
    let edits = [app, new_role("writers", false)];

    // Act
    let statements = planned(170_000, &edits).unwrap();

    // Assert
    assert_eq!(
        sql(&statements),
        [
            r#"CREATE ROLE "writers" NOLOGIN;"#,
            r#"GRANT "writers" TO "app";"#
        ]
    );
}

#[test]
fn revokes_each_grantors_membership_since_version_16() {
    // Arrange
    let mut found = server(160_000);
    found.members.push(member("readers", "app", "other"));
    let mut change = edit("app");
    change.remove_groups = vec!["readers".into()];

    // Act
    let (statements, _) = plan(&found, &schemas(vec![]), &[change]).unwrap();

    // Assert
    assert_eq!(
        sql(&statements),
        [
            r#"REVOKE "readers" FROM "app" GRANTED BY "admin";"#,
            r#"REVOKE "readers" FROM "app" GRANTED BY "other";"#
        ]
    );
}

#[test]
fn revokes_a_membership_without_a_grantor_before_version_16() {
    // Arrange
    let mut change = edit("app");
    change.remove_groups = vec!["readers".into()];

    // Act
    let statements = planned(150_000, &[change]).unwrap();

    // Assert
    assert_eq!(sql(&statements), [r#"REVOKE "readers" FROM "app";"#]);
}

#[test]
fn grants_again_the_columns_a_table_revoke_would_take() {
    // Arrange
    let column = ColumnGrant {
        role: Some("app".into()),
        table: "orders".into(),
        privilege: Privilege::Select,
        column: "total".into(),
        grantable: false,
    };

    // Act
    let (statements, _) = plan(
        &server(170_000),
        &schemas(vec![column]),
        &[on_orders("app", Privilege::Select, false)],
    )
    .unwrap();

    // Assert
    assert_eq!(
        sql(&statements),
        [
            r#"REVOKE SELECT ON TABLE "public"."orders" FROM "app";"#,
            r#"GRANT SELECT ("total") ON TABLE "public"."orders" TO "app";"#
        ]
    );
}

#[test]
fn refuses_to_take_login_from_the_connections_account() {
    // Arrange
    let change = RoleEdit {
        login: Some(false),
        ..edit("admin")
    };

    // Act
    let result = planned(170_000, &[change]);

    // Assert
    assert!(result.is_err());
}

#[test]
fn refuses_to_change_a_built_in_role() {
    // Arrange
    let change = RoleEdit {
        login: Some(true),
        ..edit("pg_monitor")
    };

    // Act
    let result = planned(170_000, &[change]);

    // Assert
    assert!(result.is_err());
}

#[test]
fn refuses_to_delete_the_connections_account() {
    // Act
    let result = drop_plan(&server(170_000), "admin", "app");

    // Assert
    assert!(result.is_err());
}

#[test]
fn hands_over_the_objects_before_deleting_a_role() {
    // Act
    let statements = drop_plan(&server(170_000), "app", "admin").unwrap();

    // Assert
    assert_eq!(
        sql(&statements),
        [
            r#"REASSIGN OWNED BY "app" TO "admin";"#,
            r#"DROP OWNED BY "app";"#,
            r#"DROP ROLE "app";"#
        ]
    );
}

// The tests below need the database from dev/docker-compose.yml. Each creates its
// own roles and schema, under names nothing else uses, and drops them.

fn profile(user: &str, environment: Environment, read_only: bool) -> Profile {
    Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        host: "127.0.0.1".into(),
        port: std::env::var("TEIU_TEST_PG_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(55432),
        engine: Engine::Postgres,
        database: "shop_dev".into(),
        user: user.into(),
        ssl: SslMode::Prefer,
        environment,
        read_only,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    }
}

async fn connect(environment: Environment, read_only: bool) -> PgSession {
    PgSession::connect(profile("teiu", environment, read_only), "teiu".into())
        .await
        .unwrap()
}

/// Names of one test, whose roles and schema are dropped even if it fails.
struct Scratch(String);

impl Scratch {
    fn new() -> Self {
        let id = uuid::Uuid::new_v4().simple().to_string();
        Self(format!("teiu_t_{}", &id[..12]))
    }

    fn name(&self, suffix: &str) -> String {
        format!("{}_{suffix}", self.0)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let prefix = self.0.clone();
        let cleanup = std::thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async {
                let session = connect(Environment::Development, false).await;
                // Fail instead of hanging on a lock the test still holds.
                run_sql(&session, "SET lock_timeout = '10s'").await;
                let sql = format!(
                    "DO $$ DECLARE r record; BEGIN \
                     EXECUTE 'DROP SCHEMA IF EXISTS {prefix} CASCADE'; \
                     FOR r IN SELECT rolname FROM pg_roles WHERE starts_with(rolname, '{prefix}') LOOP \
                       EXECUTE format('DROP OWNED BY %I', r.rolname); \
                       EXECUTE format('DROP ROLE %I', r.rolname); \
                     END LOOP; END $$"
                );
                run_sql(&session, &sql).await;
            });
        });
        let _ = cleanup.join();
    }
}

async fn run_sql(session: &PgSession, sql: &str) {
    session.execute(sql, 100, &mut |_| {}).await.unwrap();
}

/// Previews the edits against what the server has now.
async fn preview(session: &PgSession, edits: Vec<RoleEdit>) -> Result<Review> {
    let versions = session
        .list()
        .await?
        .roles
        .into_iter()
        .map(|r| (r.name, r.version))
        .collect();
    let mut schema_versions = BTreeMap::new();
    for p in edits.iter().flat_map(|e| &e.privileges) {
        let found = session.privileges(&p.schema).await?;
        schema_versions.insert(p.schema.clone(), found.version);
    }
    session
        .preview(ChangeRequest {
            versions,
            schema_versions,
            edits,
        })
        .await
}

async fn apply(session: &PgSession, review: &Review, typed: Option<&str>) -> Result<String> {
    let mut script = String::new();
    session
        .apply(review.token.as_deref().unwrap(), typed, &mut |s| {
            script = s.into();
        })
        .await?;
    Ok(script)
}

async fn exists(session: &PgSession, name: &str) -> bool {
    session
        .list()
        .await
        .unwrap()
        .roles
        .iter()
        .any(|r| r.name == name)
}

async fn table(session: &PgSession, scratch: &Scratch) -> String {
    let schema = &scratch.0;
    run_sql(
        session,
        &format!("CREATE SCHEMA {schema}; CREATE TABLE {schema}.orders (id int, total int)"),
    )
    .await;
    schema.clone()
}

fn privilege_edit(name: &str, schema: &str, privilege: Privilege, grant: bool) -> RoleEdit {
    RoleEdit {
        privileges: vec![PrivilegeEdit {
            schema: schema.into(),
            table: "orders".into(),
            privilege,
            grant,
        }],
        ..edit(name)
    }
}

#[tokio::test]
async fn creates_a_user_who_can_sign_in_with_the_password() {
    // Arrange
    let scratch = Scratch::new();
    let name = scratch.name("u");
    let session = connect(Environment::Development, false).await;
    let review = preview(&session, vec![with_password(new_role(&name, true))])
        .await
        .unwrap();

    // Act
    apply(&session, &review, None).await.unwrap();

    // Assert
    let signed_in = PgSession::connect(
        profile(&name, Environment::Development, false),
        PASSWORD.into(),
    )
    .await;
    assert!(signed_in.is_ok());
}

#[tokio::test]
async fn hands_the_history_a_script_without_the_password() {
    // Arrange
    let scratch = Scratch::new();
    let session = connect(Environment::Development, false).await;
    let change = with_password(new_role(&scratch.name("u"), true));
    let review = preview(&session, vec![change]).await.unwrap();

    // Act
    let script = apply(&session, &review, None).await.unwrap();

    // Assert
    assert!(script.contains("PASSWORD '••••••••'"), "{script}");
    assert!(!script.contains("SCRAM") && !script.contains(PASSWORD));
}

#[tokio::test]
async fn applies_nothing_when_one_statement_fails() {
    // Arrange
    let scratch = Scratch::new();
    let (first, second) = (scratch.name("a"), scratch.name("b"));
    let session = connect(Environment::Development, false).await;
    let mut one = new_role(&first, false);
    one.add_groups = vec![second.clone()];
    let mut two = new_role(&second, false);
    // A loop, which the server refuses once both roles exist.
    two.add_groups = vec![first.clone()];
    let review = preview(&session, vec![one, two]).await.unwrap();

    // Act
    let result = apply(&session, &review, None).await;

    // Assert
    assert!(result.is_err());
    assert!(!exists(&session, &first).await);
}

#[tokio::test]
async fn asks_to_reload_when_a_role_changed_after_the_review() {
    // Arrange
    let scratch = Scratch::new();
    let name = scratch.name("u");
    let session = connect(Environment::Development, false).await;
    run_sql(&session, &format!("CREATE ROLE {name}")).await;
    let change = RoleEdit {
        createdb: Some(true),
        ..edit(&name)
    };
    let review = preview(&session, vec![change]).await.unwrap();
    run_sql(&session, &format!("ALTER ROLE {name} CONNECTION LIMIT 3")).await;

    // Act
    let result = apply(&session, &review, None).await;

    // Assert
    assert_eq!(result.unwrap_err().message, stale().message);
}

#[tokio::test]
async fn refuses_to_apply_on_a_read_only_session() {
    // Arrange
    let scratch = Scratch::new();
    let name = scratch.name("u");
    let session = connect(Environment::Development, true).await;
    let review = preview(&session, vec![new_role(&name, false)])
        .await
        .unwrap();

    // Act
    let result = apply(&session, &review, None).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    assert!(!exists(&session, &name).await);
}

#[tokio::test]
async fn refuses_to_apply_on_production_until_writing_is_enabled() {
    // Arrange
    let scratch = Scratch::new();
    let session = connect(Environment::Production, false).await;
    let review = preview(&session, vec![new_role(&scratch.name("u"), false)])
        .await
        .unwrap();

    // Act
    let result = apply(&session, &review, None).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn refuses_a_token_that_was_not_reviewed() {
    // Arrange
    let session = connect(Environment::Development, false).await;

    // Act
    let result = session.apply("made-up", None, &mut |_| {}).await;

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn deletes_a_role_only_with_its_name_typed() {
    // Arrange
    let scratch = Scratch::new();
    let name = scratch.name("u");
    let session = connect(Environment::Development, false).await;
    run_sql(&session, &format!("CREATE ROLE {name}")).await;
    let review = session.preview_drop(&name, "teiu").await.unwrap();

    // Act
    let result = apply(&session, &review, Some("something else")).await;

    // Assert
    assert!(result.is_err());
    assert!(exists(&session, &name).await);
}

#[tokio::test]
async fn deletes_a_role_and_keeps_its_table_with_the_heir() {
    // Arrange
    let scratch = Scratch::new();
    let name = scratch.name("u");
    let session = connect(Environment::Development, false).await;
    let schema = table(&session, &scratch).await;
    run_sql(
        &session,
        &format!("CREATE ROLE {name}; ALTER TABLE {schema}.orders OWNER TO {name}"),
    )
    .await;
    let review = session.preview_drop(&name, "teiu").await.unwrap();

    // Act
    apply(&session, &review, Some(&name)).await.unwrap();

    // Assert
    let found = session.privileges(&schema).await.unwrap();
    assert_eq!(found.tables[0].name, "orders");
    assert!(!exists(&session, &name).await);
}

#[tokio::test]
async fn grants_and_revokes_a_table_privilege() {
    // Arrange
    let scratch = Scratch::new();
    let name = scratch.name("u");
    let session = connect(Environment::Development, false).await;
    let schema = table(&session, &scratch).await;
    run_sql(
        &session,
        &format!("CREATE ROLE {name}; GRANT INSERT, TRUNCATE ON {schema}.orders TO {name}"),
    )
    .await;
    let mut change = privilege_edit(&name, &schema, Privilege::Select, true);
    change
        .privileges
        .extend(privilege_edit(&name, &schema, Privilege::Insert, false).privileges);
    let review = preview(&session, vec![change]).await.unwrap();

    // Act
    apply(&session, &review, None).await.unwrap();

    // Assert
    let held: Vec<Privilege> = session
        .privileges(&schema)
        .await
        .unwrap()
        .grants
        .into_iter()
        .filter(|g| g.role.as_deref() == Some(&name))
        .map(|g| g.privilege)
        .collect();
    assert_eq!(held, [Privilege::Select]);
}

#[tokio::test]
async fn keeps_column_privileges_when_revoking_on_the_table() {
    // Arrange
    let scratch = Scratch::new();
    let name = scratch.name("u");
    let session = connect(Environment::Development, false).await;
    let schema = table(&session, &scratch).await;
    run_sql(
        &session,
        &format!(
            "CREATE ROLE {name}; GRANT SELECT ON {schema}.orders TO {name}; \
             GRANT SELECT (total) ON {schema}.orders TO {name}"
        ),
    )
    .await;
    let change = privilege_edit(&name, &schema, Privilege::Select, false);
    let review = preview(&session, vec![change]).await.unwrap();

    // Act
    apply(&session, &review, None).await.unwrap();

    // Assert
    let found = schema_grants(&session.meta(None).await.unwrap(), &schema)
        .await
        .unwrap();
    assert_eq!(found.columns.len(), 1);
}

#[tokio::test]
async fn applies_nothing_when_a_revoke_leaves_another_roles_grant() {
    // Arrange
    let scratch = Scratch::new();
    let (other, name) = (scratch.name("g"), scratch.name("u"));
    let session = connect(Environment::Development, false).await;
    let schema = table(&session, &scratch).await;
    run_sql(
        &session,
        &format!(
            "CREATE ROLE {other}; CREATE ROLE {name}; GRANT USAGE ON SCHEMA {schema} TO {other}; \
             GRANT SELECT ON {schema}.orders TO {other} WITH GRANT OPTION; \
             SET ROLE {other}; GRANT SELECT ON {schema}.orders TO {name}; RESET ROLE"
        ),
    )
    .await;
    let change = privilege_edit(&name, &schema, Privilege::Select, false);
    let review = preview(&session, vec![change]).await.unwrap();

    // Act
    let result = apply(&session, &review, None).await;

    // Assert
    assert!(result.unwrap_err().message.contains("did not change"));
}

#[tokio::test]
async fn names_the_other_databases_where_a_role_owns_something() {
    // Arrange
    let scratch = Scratch::new();
    let name = scratch.name("u");
    let session = connect(Environment::Development, false).await;
    run_sql(&session, &format!("CREATE ROLE {name}")).await;
    let other = PgSession::connect(
        Profile {
            database: "postgres".into(),
            ..profile("teiu", Environment::Development, false)
        },
        "teiu".into(),
    )
    .await
    .unwrap();
    let ddl = format!(
        "CREATE SCHEMA {0}; GRANT USAGE ON SCHEMA {0} TO {name}",
        scratch.0
    );
    run_sql(&other, &ddl).await;

    // Act
    let review = session.preview_drop(&name, "teiu").await;

    // Cleaned before asserting: the guard cannot reach that database.
    run_sql(&other, &format!("DROP SCHEMA {} CASCADE", scratch.0)).await;

    // Assert
    let review = review.unwrap();
    assert_eq!(review.elsewhere, ["postgres"]);
    assert_eq!(review.token, None);
}

#[tokio::test]
async fn lets_a_createrole_account_create_a_user_but_not_touch_a_superuser() {
    // Arrange
    let scratch = Scratch::new();
    let (manager, name) = (scratch.name("m"), scratch.name("u"));
    let admin = connect(Environment::Development, false).await;
    run_sql(
        &admin,
        &format!("CREATE ROLE {manager} LOGIN CREATEROLE PASSWORD '{PASSWORD}'"),
    )
    .await;
    let session = PgSession::connect(
        profile(&manager, Environment::Development, false),
        PASSWORD.into(),
    )
    .await
    .unwrap();
    let review = preview(&session, vec![with_password(new_role(&name, true))])
        .await
        .unwrap();

    // Act
    apply(&session, &review, None).await.unwrap();

    // Assert
    let roles = session.list().await.unwrap().roles;
    assert!(roles.iter().any(|r| r.name == name));
    assert!(!roles.iter().find(|r| r.name == "teiu").unwrap().editable);
    // Dropped here by its creator, before the guard drops the creator.
    run_sql(&admin, &format!("DROP ROLE {name}")).await;
}

#[tokio::test]
async fn removes_a_membership_from_a_group() {
    // Arrange
    let scratch = Scratch::new();
    let (group, name) = (scratch.name("g"), scratch.name("u"));
    let session = connect(Environment::Development, false).await;
    run_sql(
        &session,
        &format!("CREATE ROLE {group}; CREATE ROLE {name}; GRANT {group} TO {name}"),
    )
    .await;
    let change = RoleEdit {
        remove_groups: vec![group.clone()],
        ..edit(&name)
    };
    let review = preview(&session, vec![change]).await.unwrap();

    // Act
    apply(&session, &review, None).await.unwrap();

    // Assert
    let memberships = session.list().await.unwrap().memberships;
    assert!(!memberships.iter().any(|m| m.member == name));
}
