use std::collections::BTreeMap;

use super::*;
use crate::drivers::roles::Secret;
use crate::drivers::roles_admin::plan;

fn new_user(password: &str) -> RoleEdit {
    RoleEdit {
        name: "MARIA".into(),
        create: true,
        connect: Some(true),
        password: Some(Secret::new(password)),
        ..RoleEdit::default()
    }
}

fn planned(edit: RoleEdit) -> Result<Vec<Statement>> {
    plan(&Oracle, &Snapshot::default(), &BTreeMap::new(), &[edit])
}

#[test]
fn masks_the_password_of_a_new_user() {
    // Act
    let statements = planned(new_user("s3cret")).unwrap();
    let shown: Vec<&str> = statements.iter().map(|s| s.masked.as_str()).collect();

    // Assert
    assert_eq!(
        shown,
        [
            r#"CREATE USER "MARIA" IDENTIFIED BY "••••••••";"#,
            r#"GRANT CREATE SESSION TO "MARIA";"#,
        ]
    );
}

#[test]
fn refuses_a_password_that_would_end_its_quotes() {
    // Act
    let refused = planned(new_user("a\" ACCOUNT UNLOCK --"));

    // Assert
    assert!(refused.is_err());
}
