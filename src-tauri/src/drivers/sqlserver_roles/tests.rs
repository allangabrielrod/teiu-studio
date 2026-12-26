use std::collections::BTreeMap;

use super::*;
use crate::drivers::roles::Secret;
use crate::drivers::roles_admin::{drop_plan, plan};

fn server() -> Snapshot {
    Snapshot {
        roles: vec![
            principal("app", false, false),
            principal("heir", false, false),
        ],
        owned: BTreeMap::from([("app".to_owned(), vec![owned("SCHEMA", "a]b")])]),
        logins: true,
        ..Default::default()
    }
}

fn new_login() -> RoleEdit {
    RoleEdit {
        name: format!("{SERVER}maria"),
        create: true,
        server: true,
        password: Some(Secret::new("it's s3cret")),
        ..RoleEdit::default()
    }
}

fn new_user() -> RoleEdit {
    RoleEdit {
        name: "maria".into(),
        create: true,
        login_name: Some(format!("{SERVER}maria")),
        ..RoleEdit::default()
    }
}

#[test]
fn creates_the_login_before_its_user_with_the_password_masked() {
    // Act
    let statements = plan(
        &SqlServer,
        &server(),
        &BTreeMap::new(),
        &[new_user(), new_login()],
    )
    .unwrap();
    let shown: Vec<&str> = statements.iter().map(|s| s.masked.as_str()).collect();

    // Assert
    assert_eq!(
        shown,
        [
            "CREATE LOGIN [maria] WITH PASSWORD = N'••••••••';",
            "CREATE USER [maria] FOR LOGIN [maria];",
        ]
    );
}

#[test]
fn hands_over_what_a_deleted_user_owns() {
    // Act
    let statements = drop_plan(&SqlServer, &server(), "app", "heir").unwrap();

    // Assert
    assert_eq!(
        statements[0].sql,
        "ALTER AUTHORIZATION ON SCHEMA::[a]]b] TO [heir];"
    );
}
