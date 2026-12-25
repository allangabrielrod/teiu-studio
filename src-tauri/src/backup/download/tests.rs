//! No test here runs or downloads a real tool: the archives are made here, and
//! the server is this process.

use std::io::Cursor;
use std::net::TcpListener;
use std::thread;

use flate2::Compression;
use flate2::write::GzEncoder;

use super::*;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("teiu-download-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

enum Entry<'a> {
    File(&'a str),
    Link(&'a str, &'a str),
}

/// A `.tar.gz` whose names are written as they are, unsafe ones included.
fn archive(entries: &[Entry]) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for entry in entries {
        let mut header = tar::Header::new_gnu();
        let name = match entry {
            Entry::File(name) => {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_size(1);
                name
            }
            Entry::Link(name, target) => {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_size(0);
                header.as_old_mut().linkname[..target.len()].copy_from_slice(target.as_bytes());
                name
            }
        };
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_mode(0o755);
        header.set_cksum();
        let data: &[u8] = if header.size().unwrap() == 1 {
            b"x"
        } else {
            b""
        };
        builder.append(&header, data).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn tool_files() -> Vec<String> {
    let suffix = std::env::consts::EXE_SUFFIX;
    ["pg_dump", "pg_restore"]
        .map(|tool| format!("top/bin/{tool}{suffix}"))
        .into()
}

fn with_tools<'a>(tools: &'a [String], extra: Vec<Entry<'a>>) -> Vec<u8> {
    let mut entries: Vec<Entry> = tools.iter().map(|t| Entry::File(t)).collect();
    entries.extend(extra);
    archive(&entries)
}

fn unpacked(bytes: &[u8]) -> (Temp, Result<()>) {
    let dir = Temp::new();
    let file = dir.0.join("archive");
    fs::write(&file, bytes).unwrap();
    let into = dir.0.join("into");
    fs::create_dir(&into).unwrap();
    let result = unpack(&file, Format::TarGz, &into, Kind::Postgres, &|| false);
    (dir, result)
}

#[test]
fn an_entry_that_climbs_out_of_the_folder_is_refused() {
    // Arrange
    let tools = tool_files();
    let bytes = with_tools(&tools, vec![Entry::File("top/lib/../../escaped.so")]);

    // Act
    let (_dir, result) = unpacked(&bytes);

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "The archive is not safe to unpack"
    );
}

#[test]
fn a_link_that_leads_outside_the_folder_is_refused() {
    // Arrange
    let tools = tool_files();
    let link = Entry::Link("top/lib/libpq.so", "../../../etc/libpq.so");
    let bytes = with_tools(&tools, vec![link]);

    // Act
    let (_dir, result) = unpacked(&bytes);

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "The archive is not safe to unpack"
    );
}

#[test]
fn a_link_with_an_absolute_target_is_refused() {
    // Arrange
    let tools = tool_files();
    let bytes = with_tools(&tools, vec![Entry::Link("top/lib/libpq.so", "/tmp/x.so")]);

    // Act
    let (_dir, result) = unpacked(&bytes);

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "The archive is not safe to unpack"
    );
}

#[test]
fn a_link_that_climbs_after_going_down_is_refused() {
    // Arrange
    let tools = tool_files();
    let link = Entry::Link("top/lib/libpq.so", "a.so/../../../x.so");
    let bytes = with_tools(&tools, vec![link]);

    // Act
    let (_dir, result) = unpacked(&bytes);

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "The archive is not safe to unpack"
    );
}

#[cfg(unix)]
#[test]
fn a_link_to_another_library_is_made() {
    // Arrange
    let tools = tool_files();
    let extra = vec![
        Entry::File("top/lib/libpq.so.5"),
        Entry::Link("top/lib/libpq.so", "libpq.so.5"),
    ];
    let bytes = with_tools(&tools, extra);

    // Act
    let (dir, result) = unpacked(&bytes);

    // Assert
    result.unwrap();
    assert_eq!(fs::read(dir.0.join("into/lib/libpq.so")).unwrap(), b"x");
}

#[test]
fn only_the_tools_and_their_libraries_are_unpacked() {
    // Arrange
    let tools = tool_files();
    let bytes = with_tools(&tools, vec![Entry::File("top/bin/postgres")]);

    // Act
    let (dir, result) = unpacked(&bytes);

    // Assert
    result.unwrap();
    assert!(!dir.0.join("into/bin/postgres").exists());
}

#[test]
fn an_archive_without_the_tools_is_refused() {
    // Act
    let (_dir, result) = unpacked(&archive(&[Entry::File("top/LICENSE")]));

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "The archive does not hold the tools"
    );
}

#[test]
fn a_zip_is_unpacked_to_the_same_places() {
    // Arrange
    let dir = Temp::new();
    let file = dir.0.join("archive");
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for tool in tool_files() {
        zip.start_file(tool, zip::write::SimpleFileOptions::default())
            .unwrap();
    }
    fs::write(&file, zip.finish().unwrap().into_inner()).unwrap();
    let into = dir.0.join("into");
    fs::create_dir(&into).unwrap();

    // Act
    let result = unpack(&file, Format::Zip, &into, Kind::Postgres, &|| false);

    // Assert
    assert_eq!(result.map_err(|e| e.message), Ok(()));
}

/// Serves `body` once over plain HTTP, which the real client refuses.
fn serve(body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a.tar.gz", listener.local_addr().unwrap());
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&body);
    });
    url
}

/// A package whose pinned size and hash are those of `body`.
fn pinned(body: &[u8]) -> Package {
    let hash: String = Sha256::digest(body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Package {
        kind: Kind::Postgres,
        platform: "test",
        major: 17,
        version: "17.0.0",
        archive: "",
        size: body.len() as u64,
        sha256: hash.leak(),
    }
}

async fn install(downloads: &Downloads, body: Vec<u8>, package: &Package) -> Result<()> {
    let url = serve(body);
    let client = reqwest::Client::new();
    let cancel = watch::channel(false).1;
    downloads
        .install_from(&client, &url, package, |_| {}, cancel)
        .await
}

fn tools_archive() -> Vec<u8> {
    with_tools(&tool_files(), Vec::new())
}

#[tokio::test]
async fn a_download_that_matches_its_checksum_is_installed() {
    // Arrange
    let dir = Temp::new();
    let downloads = Downloads::new(dir.0.join("tools"));
    let body = tools_archive();
    let package = pinned(&body);

    // Act
    install(&downloads, body, &package).await.unwrap();

    // Assert
    assert_eq!(downloads.list()[0].id, "postgres-17.0.0");
}

#[tokio::test]
async fn a_download_that_does_not_match_its_checksum_leaves_nothing() {
    // Arrange
    let dir = Temp::new();
    let downloads = Downloads::new(dir.0.join("tools"));
    let body = tools_archive();
    let package = Package {
        sha256: "00",
        ..pinned(&body)
    };

    // Act
    let result = install(&downloads, body, &package).await;

    // Assert
    assert!(result.is_err());
    assert_eq!(fs::read_dir(dir.0.join("tools")).unwrap().count(), 0);
}

#[tokio::test]
async fn a_cancelled_download_leaves_nothing() {
    // Arrange
    let dir = Temp::new();
    let downloads = Downloads::new(dir.0.join("tools"));
    let body = tools_archive();
    let package = pinned(&body);
    let (stop, cancel) = watch::channel(false);
    stop.send(true).unwrap();
    let url = serve(body);

    // Act
    let result = downloads
        .install_from(&reqwest::Client::new(), &url, &package, |_| {}, cancel)
        .await;

    // Assert
    assert!(result.is_err());
    assert_eq!(fs::read_dir(dir.0.join("tools")).unwrap().count(), 0);
}

#[tokio::test]
async fn downloaded_tools_can_be_removed() {
    // Arrange
    let dir = Temp::new();
    let downloads = Downloads::new(dir.0.join("tools"));
    let body = tools_archive();
    let package = pinned(&body);
    install(&downloads, body, &package).await.unwrap();

    // Act
    downloads.remove("postgres-17.0.0").unwrap();

    // Assert
    assert!(downloads.list().is_empty());
}

#[test]
fn a_name_that_is_not_listed_cannot_be_removed() {
    // Arrange
    let dir = Temp::new();
    let downloads = Downloads::new(dir.0.join("tools"));

    // Act
    let result = downloads.remove("..");

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn the_client_refuses_an_address_without_tls() {
    // Arrange
    let url = serve(Vec::new());

    // Act
    let result = client().unwrap().get(&url).send().await;

    // Assert
    assert!(result.is_err());
}

#[test]
fn a_redirect_to_another_host_is_not_allowed() {
    // Act
    let url = reqwest::Url::parse("https://example.com/postgresql.tar.gz").unwrap();

    // Assert
    assert!(!allowed(&url));
}

#[test]
fn every_pinned_archive_is_on_an_allowed_origin() {
    // Act
    let all = packages::PACKAGES
        .iter()
        .all(|p| allowed(&reqwest::Url::parse(&p.url()).unwrap()));

    // Assert
    assert!(all);
}

#[test]
fn every_pinned_archive_has_a_whole_sha256() {
    // Act
    let all = packages::PACKAGES
        .iter()
        .all(|p| p.sha256.len() == 64 && p.sha256.bytes().all(|b| b.is_ascii_hexdigit()));

    // Assert
    assert!(all);
}

#[test]
fn the_offered_version_is_the_closest_one_not_older_than_the_server() {
    // Act
    let found = closest(Kind::Postgres, "x86_64-unknown-linux-gnu", 16);

    // Assert
    assert_eq!(found.map(|p| p.major), Some(16));
}

#[test]
fn nothing_is_offered_for_a_server_newer_than_every_pinned_version() {
    // Act
    let found = closest(Kind::Mysql, "x86_64-unknown-linux-gnu", 26);

    // Assert
    assert!(found.is_none());
}

#[cfg(unix)]
#[test]
fn an_installed_tool_comes_before_a_downloaded_one_closer_to_the_server() {
    use std::os::unix::fs::PermissionsExt;

    // Arrange: fake tools, which only print a version.
    let dir = Temp::new();
    let tool = |folder: &str, version: u32| {
        let bin = dir.0.join(folder).join("bin");
        fs::create_dir_all(&bin).unwrap();
        let path = bin.join("pg_dump");
        fs::write(&path, format!("#!/bin/sh\necho 'pg_dump {version}.0'\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        bin
    };
    let installed = tool("installed", 18);
    let downloaded = tool("downloaded", 17);
    File::create(dir.0.join("downloaded").join(MARKER)).unwrap();

    // Act
    let chosen = crate::backup::tool("pg_dump", &[downloaded, installed], 17).unwrap();

    // Assert
    assert_eq!(chosen.major, 18);
}
