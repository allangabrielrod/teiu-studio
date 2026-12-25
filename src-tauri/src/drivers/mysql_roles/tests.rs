use std::collections::BTreeMap;

use super::*;
use crate::drivers::roles::Secret;
use crate::drivers::roles_admin::{drop_plan, plan};

const PASSWORD: &str = "it's a \\ s3cret";

fn server() -> Snapshot {
    let account = |name: &str, group, current| Role {
        current,
        ..new_account(name, group)
    };
    Snapshot {
        roles: vec![
            account("admin@%", false, true),
            account("app@%", false, false),
            account("readers@%", true, false),
        ],
        members: vec![Member {
            group: "readers@%".into(),
            member: "admin@%".into(),
            inherits: true,
            admin: false,
            manages: false,
        }],
        ..Default::default()
    }
}

fn edit(name: &str) -> RoleEdit {
    RoleEdit {
        name: name.into(),
        ..RoleEdit::default()
    }
}

fn planned(edit: RoleEdit) -> Result<Vec<Statement>> {
    plan(&MySql, &server(), &BTreeMap::new(), &[edit])
}

#[test]
fn escapes_the_password_in_the_statement() {
    // Arrange
    let mut change = edit("app@%");
    change.password = Some(Secret::new(PASSWORD));

    // Act
    let statements = planned(change).unwrap();

    // Assert
    assert_eq!(
        statements[0].sql,
        r"ALTER USER 'app'@'%' IDENTIFIED BY 'it''s a \\ s3cret';"
    );
}

#[test]
fn masks_the_password_in_what_is_shown() {
    // Arrange
    let mut change = edit("app@%");
    change.password = Some(Secret::new(PASSWORD));

    // Act
    let statements = planned(change).unwrap();

    // Assert
    assert_eq!(
        statements[0].masked,
        "ALTER USER 'app'@'%' IDENTIFIED BY '••••••••';"
    );
}

#[test]
fn refuses_a_new_name_that_would_need_quoting() {
    // Arrange
    let change = RoleEdit {
        create: true,
        group: true,
        ..edit("a'; DROP USER x; --@%")
    };

    // Act
    let refused = planned(change);

    // Assert
    assert!(refused.is_err());
}

#[test]
fn refuses_to_take_a_role_the_connection_has() {
    // Arrange
    let change = RoleEdit {
        remove_groups: vec!["readers@%".into()],
        ..edit("admin@%")
    };

    // Act
    let refused = planned(change);

    // Assert
    assert_eq!(
        refused.unwrap_err().message,
        "The account used by this connection cannot lose its rights"
    );
}

#[test]
fn refuses_to_delete_a_role_the_connection_has() {
    // Act
    let refused = drop_plan(&MySql, &server(), "readers@%", "");

    // Assert
    assert_eq!(
        refused.unwrap_err().message,
        "The account used by this connection cannot be deleted"
    );
}
