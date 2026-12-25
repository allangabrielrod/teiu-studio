use super::*;

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("si-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn folders(&self) -> Folders {
        Folders {
            data: self.0.join("data"),
            config: self.0.join("config"),
        }
    }

    fn list(&self, text: &str) {
        fs::create_dir_all(self.0.join("config")).unwrap();
        fs::write(self.folders().mime_apps(), text).unwrap();
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn appimage() -> Install {
    Install::AppImage("/home/u/Apps/Teiu.AppImage".into())
}

const ALL: Choices = Choices {
    default_app: true,
    open_with: true,
    menu: true,
};
const NONE: Choices = Choices {
    default_app: false,
    open_with: false,
    menu: false,
};
const OTHERS: &str = "[Default Applications]\n\
    text/plain=gedit.desktop\n\
    application/sql=other.desktop;\n";

#[test]
fn applying_every_choice_is_read_back() {
    // Arrange
    let home = Home::new();

    // Act
    apply(&appimage(), &home.folders(), ALL).unwrap();

    // Assert
    assert_eq!(read(&appimage(), &home.folders()).unwrap(), ALL);
}

#[test]
fn choosing_nothing_writes_nothing() {
    // Arrange
    let home = Home::new();

    // Act
    apply(&appimage(), &home.folders(), NONE).unwrap();

    // Assert
    assert_eq!(fs::read_dir(&home.0).unwrap().count(), 0);
}

#[test]
fn taking_every_choice_back_leaves_no_file() {
    // Arrange
    let home = Home::new();
    let folders = home.folders();
    apply(&appimage(), &folders, ALL).unwrap();

    // Act
    apply(&appimage(), &folders, NONE).unwrap();

    // Assert
    let left = [folders.entry(), folders.icon(), folders.mime_apps()];
    assert!(left.iter().all(|path| !path.exists()));
}

#[test]
fn taking_the_default_back_restores_the_previous_application() {
    // Arrange
    let home = Home::new();
    home.list(OTHERS);
    apply(&appimage(), &home.folders(), ALL).unwrap();

    // Act
    apply(&appimage(), &home.folders(), NONE).unwrap();

    // Assert
    let list = fs::read_to_string(home.folders().mime_apps()).unwrap();
    assert_eq!(list, OTHERS);
}

#[test]
fn the_default_goes_ahead_of_the_applications_already_listed() {
    // Act
    let list = associate(OTHERS, DEFAULTS, "ours.desktop", true);

    // Assert
    assert_eq!(
        list,
        "[Default Applications]\ntext/plain=gedit.desktop\napplication/sql=ours.desktop;other.desktop;\n"
    );
}

#[test]
fn an_entry_without_the_menu_is_hidden_from_it() {
    // Arrange
    let choices = Choices { menu: false, ..ALL };

    // Act
    let entry = desktop_entry(Path::new("/a.AppImage"), choices).unwrap();

    // Assert
    assert!(entry.contains("\nNoDisplay=true\n"));
}

#[test]
fn an_entry_without_open_with_declares_no_file_type() {
    // Arrange
    let choices = Choices { menu: true, ..NONE };

    // Act
    let entry = desktop_entry(Path::new("/a.AppImage"), choices).unwrap();

    // Assert
    assert!(!entry.contains("MimeType="));
}

#[test]
fn the_path_is_quoted_for_the_exec_line() {
    // Act
    let exec = quoted(r#"/a b/$x/100%/"q".AppImage"#);

    // Assert
    assert_eq!(exec, r#""/a b/\\$x/100%%/\\"q\\".AppImage""#);
}

#[test]
fn a_path_with_a_line_break_is_refused() {
    // Act
    let entry = desktop_entry(Path::new("/a\nExec=x.AppImage"), ALL);

    // Assert
    assert!(entry.is_err());
}

#[test]
fn a_package_only_changes_the_default_application() {
    // Arrange
    let home = Home::new();

    // Act
    apply(&Install::Package, &home.folders(), ALL).unwrap();

    // Assert
    let list = fs::read_to_string(home.folders().mime_apps()).unwrap();
    assert_eq!(
        (list.as_str(), home.0.join("data").exists()),
        (
            "[Default Applications]\napplication/sql=teiu-studio.desktop;\n",
            false
        )
    );
}

#[cfg(unix)]
#[test]
fn a_linked_list_stays_a_link() {
    // Arrange
    let home = Home::new();
    let target = home.0.join("dotfiles-mimeapps.list");
    fs::write(&target, OTHERS).unwrap();
    fs::create_dir_all(home.0.join("config")).unwrap();
    std::os::unix::fs::symlink(&target, home.folders().mime_apps()).unwrap();

    // Act
    apply(&appimage(), &home.folders(), ALL).unwrap();

    // Assert
    assert!(home.folders().mime_apps().is_symlink());
}

#[test]
fn a_list_that_is_not_text_stops_before_anything_is_written() {
    // Arrange
    let home = Home::new();
    fs::create_dir_all(home.0.join("config")).unwrap();
    fs::write(home.folders().mime_apps(), [0xff, 0xfe]).unwrap();

    // Act
    let applied = apply(&appimage(), &home.folders(), ALL);

    // Assert
    assert_eq!(
        (applied.is_err(), home.folders().entry().exists()),
        (true, false)
    );
}

#[test]
fn an_appimage_is_recognized_from_inside_its_folder() {
    // Act
    let install = install_of(
        Path::new("/tmp/.mount_x/usr/bin/teiu-studio"),
        Some("/home/u/t.AppImage".into()),
        Some("/tmp/.mount_x".into()),
        false,
    );

    // Assert
    assert_eq!(
        install,
        Some(Install::AppImage("/home/u/t.AppImage".into()))
    );
}

#[test]
fn the_variables_of_another_appimage_are_ignored() {
    // Act
    let install = install_of(
        Path::new("/usr/bin/teiu-studio"),
        Some("/home/u/editor.AppImage".into()),
        Some("/tmp/.mount_editor".into()),
        true,
    );

    // Assert
    assert_eq!(install, Some(Install::Package));
}

#[test]
fn an_unpacked_build_has_nothing_to_set_up() {
    // Act
    let install = install_of(Path::new("/home/u/target/teiu-studio"), None, None, true);

    // Assert
    assert_eq!(install, None);
}
