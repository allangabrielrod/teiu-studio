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
