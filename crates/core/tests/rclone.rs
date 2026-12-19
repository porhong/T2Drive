//! Runs the real rclone against the drive server, with Telegram replaced by an in-memory one.
//!
//! Needs the bundled binary: `npm run fetch:binaries`, then `cargo test -- --ignored`.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, SystemTime},
};

use t2drive_core::{
    cache::DiskCache,
    config::Store,
    mount::{remote_env, waiting_uploads},
    remote::Remote,
    testing::FakeTelegram,
    transfers::Transfers,
    workspace::{Workspace, WorkspaceOptions},
};

fn exe() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../src-tauri/binaries/rclone-x86_64-pc-windows-msvc.exe")
}

fn rclone(space: &Workspace, cache: &Path, args: &[&str]) -> String {
    let out = Command::new(exe())
        .args(args)
        .args(["--config=NUL", "--retries=1"])
        .envs(remote_env(space.server.port, &space.server.token))
        .env("RCLONE_CACHE_DIR", cache)
        .output()
        .expect("rclone is missing: run `npm run fetch:binaries`");
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "rclone {args:?}\n{text}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the rclone binary"]
async fn rclone_copies_a_folder_there_and_back() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    std::fs::create_dir_all(source.join("Ünï & co/deep #1")).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_500_000_000);
    for (name, len) in [
        ("empty.txt", 0),
        ("small 100%.txt", 12),
        ("Ünï & co/ខ្មែរ.bin", 700_000),
        ("Ünï & co/deep #1/large.bin", 23_456_789),
    ] {
        let data: Vec<u8> =
            (0..len).map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        std::fs::write(source.join(name), data).unwrap();
        let file = std::fs::File::options().write(true).open(source.join(name)).unwrap();
        file.set_modified(old).unwrap();
    }

    let tg = Arc::new(FakeTelegram::default());
    let space = Workspace::open(WorkspaceOptions {
        remote: tg.clone(),
        store: Arc::new(Store::open(dir.path())),
        index_file: dir.path().join("index.json"),
        previews: Arc::new(DiskCache::open(dir.path().join("previews"), 64 << 20)),
        transfers: Transfers::default(),
        folder_channels: Arc::new(AtomicBool::new(true)),
        main_channel_lost: false,
    })
    .await
    .unwrap();
    space.enable_encryption("a test password".into()).await.unwrap();

    let (source, back) = (source.to_str().unwrap(), dir.path().join("back"));
    let cache = dir.path();
    rclone(&space, cache, &["copy", source, "T2DRIVE:Backup"]);
    rclone(&space, cache, &["check", "--download", source, "T2DRIVE:Backup"]);
    // Nothing to do the second time, because sizes and dates were kept.
    let before = space.index.revision();
    rclone(&space, cache, &["copy", source, "T2DRIVE:Backup"]);
    assert_eq!(space.index.revision(), before);

    rclone(&space, cache, &["moveto", "T2DRIVE:Backup", "T2DRIVE:Moved"]);
    rclone(&space, cache, &["copy", "T2DRIVE:Moved", back.to_str().unwrap()]);
    rclone(&space, cache, &["check", "--download", source, back.to_str().unwrap()]);
    let about = rclone(&space, cache, &["about", "T2DRIVE:"]);
    assert!(about.contains("Free"), "{about}");

    rclone(&space, cache, &["purge", "T2DRIVE:Moved"]);
    assert_eq!(space.index.read(|t| t.iter().count()), 0);
}

/// The check for unsent files reads rclone's own records, so it has to match the real thing.
/// `serve` uses the same disk cache as `mount` but needs no driver.
#[test]
#[ignore = "needs the rclone binary"]
fn files_waiting_in_rclones_cache_are_counted() {
    let dir = tempfile::tempdir().unwrap();
    let (cache, stored) = (dir.path().join("cache"), dir.path().join("stored"));
    std::fs::create_dir_all(&stored).unwrap();
    std::fs::write(stored.join("sent.txt"), b"already there").unwrap();
    assert_eq!(waiting_uploads(&cache), 0);

    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap().to_string();
    drop(free);
    let mut server = Command::new(exe())
        .args(["serve", "webdav", stored.to_str().unwrap(), "--addr", &address, "--config=NUL"])
        .args(["--vfs-cache-mode=full", "--vfs-write-back=1h"])
        .env("RCLONE_CACHE_DIR", &cache)
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    while std::net::TcpStream::connect(&address).is_err() {
        assert!(started.elapsed() < Duration::from_secs(30), "rclone did not start");
        std::thread::sleep(Duration::from_millis(100));
    }

    let source = dir.path().join("new.txt");
    std::fs::write(&source, b"not sent yet").unwrap();
    let client = |from: &str, to: &str| {
        Command::new(exe())
            .args(["copyto", from, to, "--config=NUL", "--retries=1"])
            .env("RCLONE_WEBDAV_URL", format!("http://{address}/"))
            .status()
            .unwrap()
            .success()
    };
    let back = dir.path().join("back.txt");
    let read = client(":webdav:sent.txt", back.to_str().unwrap());
    let written = client(source.to_str().unwrap(), ":webdav:folder/new.txt");
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(read && written);
    assert_eq!(waiting_uploads(&cache), 1, "only the file that was not sent");
}

/// What Explorer does when a channel folder is dragged into another folder.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the rclone binary"]
async fn rclone_moves_a_channel_folder_without_uploading_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let tg = Arc::new(FakeTelegram::default());
    let space = Workspace::open(WorkspaceOptions {
        remote: tg.clone(),
        store: Arc::new(Store::open(dir.path())),
        index_file: dir.path().join("index.json"),
        previews: Arc::new(DiskCache::open(dir.path().join("previews"), 0)),
        transfers: Transfers::default(),
        folder_channels: Arc::new(AtomicBool::new(true)),
        main_channel_lost: false,
    })
    .await
    .unwrap();
    let chat = tg.create_channel("ACC").await.unwrap();
    tg.post(Some(&chat), "one.jpg", "", b"one");
    space.folders.channels(true).await.unwrap();
    space.folders.choose(&[chat.key()], &[]).await.unwrap();
    space.refresh_folders().await.unwrap();

    let cache = dir.path().join("cache");
    rclone(&space, &cache, &["mkdir", "T2DRIVE:Work/Clients"]);
    rclone(&space, &cache, &["moveto", "T2DRIVE:ACC", "T2DRIVE:Work/Clients/ACC"]);
    tg.post(Some(&chat), "two.jpg", "", b"two");
    space.refresh_folders().await.unwrap();
    let files = rclone(&space, &cache, &["lsf", "-R", "--files-only", "T2DRIVE:"]);
    assert_eq!(
        files.split_whitespace().collect::<Vec<_>>(),
        ["Work/Clients/ACC/one.jpg", "Work/Clients/ACC/two.jpg"]
    );
    assert_eq!(tg.messages(Some(&chat)).len(), 2);
}
