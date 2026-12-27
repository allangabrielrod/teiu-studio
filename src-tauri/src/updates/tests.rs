use super::*;

const BUNDLED: &str = "/Applications/Teiú Studio.app/Contents/MacOS/teiu-studio";

#[test]
fn updates_a_macos_app_bundle() {
    // Act
    let kind = install_kind("macos", Some(BundleType::App), Path::new(BUNDLED));

    // Assert
    assert_eq!(kind, Some(Install::Plugin));
}

#[test]
fn leaves_a_bare_macos_binary_alone() {
    // Act
    let kind = install_kind(
        "macos",
        Some(BundleType::App),
        Path::new("/src/target/release/teiu-studio"),
    );

    // Assert
    assert_eq!(kind, None);
}

#[test]
fn installs_a_deb_with_dpkg() {
    // Act
    let kind = install_kind(
        "linux",
        Some(BundleType::Deb),
        Path::new("/usr/bin/teiu-studio"),
    );

    // Assert
    assert_eq!(kind, Some(Install::Package("dpkg", "-i")));
}

#[test]
fn leaves_a_linux_build_of_unknown_packaging_alone() {
    // Act
    let kind = install_kind("linux", None, Path::new("/usr/bin/teiu-studio"));

    // Assert
    assert_eq!(kind, None);
}

#[test]
fn reads_the_size_of_the_file_to_download() {
    // Arrange
    let manifest = serde_json::json!({ "platforms": {
        "linux-x86_64": { "url": "https://example/a", "size": 1 },
        "linux-x86_64-deb": { "url": "https://example/b", "size": 2 },
    }});

    // Act
    let size = size_of(&manifest, "https://example/b");

    // Assert
    assert_eq!(size, Some(2));
}

#[test]
fn takes_a_dismissed_password_prompt_as_refused() {
    // Act
    let refused = prompt_refused(Some(126));

    // Assert
    assert!(refused);
}

#[test]
fn takes_a_failed_package_install_as_a_failure() {
    // Act
    let refused = prompt_refused(Some(1));

    // Assert
    assert!(!refused);
}

#[test]
fn forgets_to_install_on_quit_after_a_failure() {
    // Arrange
    let updates = Updates::default();
    updates.on_quit.store(true, Ordering::SeqCst);

    // Act
    updates.tried(&Err(DbError::other("broken")));

    // Assert
    assert!(!updates.on_quit.load(Ordering::SeqCst));
}

#[test]
fn still_installs_on_quit_after_a_dismissed_prompt() {
    // Arrange
    let updates = Updates::default();
    updates.on_quit.store(true, Ordering::SeqCst);

    // Act
    updates.tried(&Err(cancelled()));

    // Assert
    assert!(updates.on_quit.load(Ordering::SeqCst));
}

#[test]
fn installs_only_packages_whose_signature_names_the_version() {
    // Act
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();

    // Assert
    assert_eq!(config["plugins"]["updater"]["requireSignedVersion"], true);
}

/// `pkexec` and the package program stand-ins: `env` runs the script as this user, and
/// the program is a script that `body` writes, given the flag and the package's path.
#[cfg(unix)]
fn handed_over(name: &str, body: &str) -> (std::process::ExitStatus, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let folder = std::env::temp_dir().join(format!("teiu-package-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join("program");
    std::fs::write(
        &program,
        format!("#!/bin/sh\ncd '{}'\n{body}\n", folder.display()),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let root = std::process::Command::new("env");
    let status = hand_over(root, b"verified", program.to_str().unwrap(), "-i").unwrap();
    (status, folder)
}

#[cfg(unix)]
#[test]
fn installs_the_bytes_that_were_verified() {
    // Act
    let (_, folder) = handed_over("bytes", "cat \"$2\" > installed");

    // Assert
    let installed = std::fs::read(folder.join("installed")).unwrap();
    std::fs::remove_dir_all(folder).unwrap();
    assert_eq!(installed, b"verified");
}

#[cfg(unix)]
#[test]
fn keeps_the_package_where_only_its_installer_can_reach() {
    // Act
    let (_, folder) = handed_over("folder", "ls -ld \"$(dirname \"$2\")\" > mode");

    // Assert
    let mode = std::fs::read_to_string(folder.join("mode")).unwrap();
    std::fs::remove_dir_all(folder).unwrap();
    assert!(mode.starts_with("drwx------"), "{mode}");
}

#[cfg(unix)]
#[test]
fn leaves_no_package_behind() {
    // Act
    let (_, folder) = handed_over("left", "echo \"$2\" > path");

    // Assert
    let path = std::fs::read_to_string(folder.join("path")).unwrap();
    std::fs::remove_dir_all(folder).unwrap();
    assert!(!Path::new(path.trim()).exists());
}

#[cfg(unix)]
#[test]
fn does_not_take_a_failed_installer_for_a_dismissed_prompt() {
    // Act
    let (status, folder) = handed_over("failed", "exit 127");

    // Assert
    std::fs::remove_dir_all(folder).unwrap();
    assert!(!prompt_refused(status.code()));
}
