//! The test that runs the client needs the server from dev/docker-compose.yml,
//! whose own tools are run through dev/mysql-tools unless `TEIU_MYSQL_BIN` names
//! a folder with others.

use super::*;
use crate::drivers::Ssh;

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

fn tunneled(ssl: SslMode) -> Profile {
    Profile {
        host: "db.internal".into(),
        ssl,
        ssh: Some(Ssh {
            host: "bastion".into(),
            port: 22,
            user: "deploy".into(),
            method: Default::default(),
            key_file: "~/.ssh/id_ed25519".into(),
        }),
        ..profile()
    }
}

fn client() -> Tool {
    Tool {
        path: PathBuf::from("/usr/bin/mysql"),
        major: 8,
    }
}

fn connected(profile: &Profile, password: &str) -> Client {
    connecting(&client(), profile, password, None).unwrap()
}

fn arguments(client: &Client) -> Vec<String> {
    client
        .command
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

fn options_of(client: &Client) -> PathBuf {
    client.private.0.join(OPTIONS)
}

fn container_tools() -> Vec<PathBuf> {
    let chosen = std::env::var_os("TEIU_MYSQL_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../dev/mysql-tools"));
    vec![chosen]
}

#[test]
fn keeps_the_password_out_of_the_arguments() {
    // Act
    let client = connected(&profile(), "s3cret-word");

    // Assert
    assert!(
        arguments(&client)
            .iter()
            .all(|a| !a.contains("s3cret-word"))
    );
}

#[test]
fn keeps_the_password_out_of_the_environment() {
    // Act
    let client = connected(&profile(), "s3cret-word");

    // Assert
    assert!(
        client
            .command
            .get_envs()
            .all(|(_, v)| !v.is_some_and(|v| v.to_string_lossy().contains("s3cret-word")))
    );
}

#[test]
fn reads_no_option_file_but_its_own() {
    // Act
    let client = connected(&profile(), "");

    // Assert
    assert!(arguments(&client)[0].starts_with("--defaults-file="));
}

#[test]
fn quotes_a_password_for_the_option_file() {
    // Act
    let file = option_file("a\"b\\c #d");

    // Assert
    assert_eq!(file, "[client]\npassword=\"a\\\"b\\\\c #d\"\n");
}

#[cfg(unix)]
#[test]
fn only_this_user_can_read_the_password_file() {
    use std::os::unix::fs::PermissionsExt;
    // Arrange
    let client = connected(&profile(), "s3cret-word");

    // Act
    let mode = fs::metadata(options_of(&client))
        .unwrap()
        .permissions()
        .mode();

    // Assert
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn removes_the_password_file_with_the_tool() {
    // Arrange
    let client = connected(&profile(), "s3cret-word");
    let options = options_of(&client);

    // Act
    drop(client);

    // Assert
    assert!(!options.exists());
}

#[test]
fn removes_the_password_file_once_the_tool_writes() {
    // Arrange
    let client = connected(&profile(), "s3cret-word");
    let mut output = SignedIn {
        from: &b"-- MySQL dump"[..],
        options: Some(options_of(&client)),
    };

    // Act
    let _ = output.read(&mut [0; 4]).unwrap();

    // Assert
    assert!(!options_of(&client).exists());
}

#[test]
fn removes_what_a_killed_run_left_behind() {
    // Arrange
    let temp = std::env::temp_dir().join(format!("teiu-sweep-{}", uuid::Uuid::new_v4()));
    let left = temp.join(format!("{PRIVATE_PREFIX}left"));
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join(OPTIONS), "[client]\n").unwrap();

    // Act
    sweep(&temp, Duration::ZERO);

    // Assert
    assert!(!left.exists());
    let _ = fs::remove_dir_all(temp);
}

#[test]
fn verifies_the_certificate_when_asked_to() {
    // Arrange
    let profile = Profile {
        ssl: SslMode::VerifyFull,
        ..profile()
    };

    // Act
    let client = connected(&profile, "");

    // Assert
    assert!(arguments(&client).contains(&"--ssl-mode=VERIFY_IDENTITY".to_owned()));
}

#[test]
fn refuses_to_verify_identity_through_a_tunnel() {
    // Arrange
    let profile = tunneled(SslMode::VerifyFull);
    let local = "127.0.0.1:40000".parse().unwrap();

    // Act
    let result = connecting(&client(), &profile, "", Some(local));

    // Assert
    assert!(result.is_err());
}

#[test]
fn connects_a_tunneled_tool_to_the_local_end_of_the_tunnel() {
    // Arrange
    let profile = tunneled(SslMode::Require);
    let local = "127.0.0.1:40000".parse().unwrap();

    // Act
    let client = connecting(&client(), &profile, "", Some(local)).unwrap();

    // Assert
    let arguments = arguments(&client);
    assert!(arguments.contains(&"--host=127.0.0.1".to_owned()));
    assert!(arguments.contains(&"--port=40000".to_owned()));
}

#[test]
fn builds_no_command_for_a_tunneled_connection_without_its_forward() {
    // Act
    let result = connecting(&client(), &tunneled(SslMode::Off), "", None);

    // Assert
    assert!(result.is_err());
}

#[cfg(unix)]
#[test]
fn refuses_a_client_that_cannot_turn_its_commands_off() {
    use std::os::unix::fs::PermissionsExt;
    // Arrange
    let dir = std::env::temp_dir().join(format!("teiu-old-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mysql");
    fs::write(&path, "#!/bin/sh\necho '  --binary-mode'\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();

    // Act
    let result = sandbox(&Tool { path, major: 8 });

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "{0} cannot restore safely: update it"
    );
    let _ = fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn leaves_mariadb_tools_out() {
    use std::os::unix::fs::PermissionsExt;
    // Arrange
    let dir = std::env::temp_dir().join(format!("teiu-maria-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mysql");
    fs::write(
        &path,
        "#!/bin/sh\necho 'mysql Ver 15.1 Distrib 10.11.6-MariaDB'\n",
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();

    // Act
    let found = find("mysql", std::slice::from_ref(&dir));

    // Assert
    assert!(found.is_empty());
    let _ = fs::remove_dir_all(dir);
}

/// What the client does with `input`, run as a restore runs it, with no check of
/// the file before it.
fn run_client(input: &str) -> (bool, String) {
    let tool = tool("mysql", &container_tools(), 8).unwrap();
    let mut client = connecting(&tool, &profile(), "teiu", None).unwrap();
    let mut child = client
        .command
        .args(sandbox(&tool).unwrap())
        .args(["--batch", "--database=shop_dev"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    (output.status.success(), text)
}

#[test]
fn the_client_runs_no_program_for_a_backslash_command() {
    // Act
    let (succeeded, output) = run_client("\\! echo ran-on-this-computer\n");

    // Assert
    assert!(!succeeded);
    assert!(!output.contains("ran-on-this-computer"));
}

#[test]
fn the_client_runs_no_program_for_a_system_command() {
    // Act
    let (succeeded, output) = run_client("system echo ran-on-this-computer\n");

    // Assert
    assert!(!succeeded);
    assert!(!output.contains("ran-on-this-computer"));
}

#[test]
fn the_client_runs_no_program_for_a_command_in_an_executable_comment() {
    // Act
    let (succeeded, output) = run_client("/*! \\! echo ran-on-this-computer */;\n");

    // Assert
    assert!(!succeeded);
    assert!(!output.contains("ran-on-this-computer"));
}
