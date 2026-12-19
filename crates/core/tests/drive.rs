//! The whole data path except Telegram itself: HTTP requests as rclone sends them, through the
//! index, encryption and upload code, into an in-memory Telegram that enforces the real limits.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use t2drive_core::{
    Error, Result,
    cache::DiskCache,
    config::Store,
    index::ImportChat,
    remote::{CHUNK, ChatKind, ChatRef, Remote},
    testing::FakeTelegram,
    transfers::Transfers,
    upload::{Upload, UploadTarget},
    workspace::{Encryption, Workspace, WorkspaceOptions},
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

struct Computer {
    space: Workspace,
    dir: TempDir,
}

async fn open(tg: &Arc<FakeTelegram>, dir: &TempDir, folders: bool) -> Result<Workspace> {
    Workspace::open(WorkspaceOptions {
        remote: tg.clone(),
        store: Arc::new(Store::open(dir.path())),
        index_file: dir.path().join("index.json"),
        previews: Arc::new(DiskCache::open(dir.path().join("previews"), 64 << 20)),
        transfers: Transfers::default(),
        folder_channels: Arc::new(AtomicBool::new(folders)),
        main_channel_lost: false,
    })
    .await
}

impl Computer {
    async fn new(tg: &Arc<FakeTelegram>, folders: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self { space: open(tg, &dir, folders).await.unwrap(), dir }
    }

    async fn send(&self, method: &str, path: &str, headers: &str, body: &[u8]) -> (u16, Vec<u8>) {
        let auth = format!("Authorization: Bearer {}\r\n", self.space.server.token);
        raw(self.space.server.port, method, path, &format!("{auth}{headers}"), body).await
    }

    async fn put(&self, path: &str, body: &[u8]) -> u16 {
        self.send("PUT", path, "", body).await.0
    }

    async fn get(&self, path: &str) -> Vec<u8> {
        let (status, body) = self.send("GET", path, "", b"").await;
        assert_eq!(status, 200, "GET {path}");
        body
    }

    fn paths(&self) -> Vec<String> {
        self.space.index.read(|t| t.snapshot().nodes.into_iter().map(|n| n.path).collect())
    }
}

async fn raw(port: u16, method: &str, path: &str, headers: &str, body: &[u8]) -> (u16, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    // A refused upload closes the connection before reading all of it.
    let _ = stream.write_all(body).await;
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer).await;
    let split = answer.windows(4).position(|w| w == b"\r\n\r\n").expect("an HTTP response");
    let head = String::from_utf8_lossy(&answer[..split]).to_ascii_lowercase();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let mut rest = &answer[split + 4..];
    if !head.contains("transfer-encoding: chunked") {
        return (status, rest.to_vec());
    }
    let mut body = Vec::new();
    // A failed download ends without the final empty chunk.
    while let Some(line) = rest.windows(2).position(|w| w == b"\r\n") {
        let size = usize::from_str_radix(std::str::from_utf8(&rest[..line]).unwrap(), 16).unwrap();
        if size == 0 {
            break;
        }
        body.extend_from_slice(&rest[line + 2..line + 2 + size]);
        rest = &rest[line + 4 + size..];
    }
    (status, body)
}

/// Bytes that differ everywhere, so a shifted or repeated chunk is noticed.
fn sample(len: usize) -> Vec<u8> {
    let mut x = 0x9E37_79B9_u32;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as u8
    };
    (0..len).map(|_| next()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn files_of_every_size_come_back_unchanged() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, false).await;
    for len in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 10 << 20, (10 << 20) + 1, (12 << 20) + 345] {
        let data = sample(len);
        assert_eq!(pc.put("/a%20b.bin", &data).await, if len == 0 { 201 } else { 204 });
        assert!(pc.get("/a%20b.bin").await == data, "{len} bytes");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ranges_work_with_and_without_encryption() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, false).await;
    let data = sample((3 << 20) + 777);
    let ranges = [
        (0, 0),
        (65_535, 65_536),
        (524_280, 524_300),
        (1_000_000, 2_500_000),
        (3 << 20, (3 << 20) + 776),
    ];
    for encrypted in [false, true] {
        if encrypted {
            pc.space.enable_encryption("long enough".into()).await.unwrap();
        }
        assert!(pc.put("/r.bin", &data).await < 300);
        for (from, to) in ranges {
            let range = format!("Range: bytes={from}-{to}\r\n");
            let (status, body) = pc.send("GET", "/r.bin", &range, b"").await;
            assert_eq!(status, 206);
            assert!(body == data[from..=to], "{from}-{to}, encrypted: {encrypted}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn encrypted_files_reveal_nothing_and_open_on_another_computer() {
    let tg = Arc::new(FakeTelegram::default());
    let one = Computer::new(&tg, false).await;
    one.space.enable_encryption("correct horse".into()).await.unwrap();
    let secret = b"the treasure is under the old tree".repeat(5000);
    assert_eq!(one.put("/treasure.txt", &secret).await, 201);
    one.space.push().await.unwrap();

    let stored = tg.messages(None);
    assert_eq!(stored.len(), 1);
    assert!(!stored[0].data.windows(8).any(|w| w == b"treasure"));
    assert!(!format!("{}{}", stored[0].name, stored[0].caption).contains("treasure"));

    let two = Computer::new(&tg, false).await;
    assert_eq!(two.space.encryption(), Encryption::Locked);
    assert_eq!(two.send("GET", "/treasure.txt", "", b"").await.0, 403);
    // While locked, nothing may be uploaded in readable form.
    assert_eq!(two.put("/plain.txt", b"readable").await, 403);
    assert_eq!(tg.messages(None).len(), 1);

    assert!(matches!(two.space.unlock("wrong horse".into()).await, Err(Error::WrongPassword)));
    two.space.unlock("correct horse".into()).await.unwrap();
    assert!(two.get("/treasure.txt").await == secret);

    two.space.change_password("correct horse".into(), "battery staple".into()).await.unwrap();
    let three = Computer::new(&tg, false).await;
    assert!(three.space.unlock("correct horse".into()).await.is_err());
    three.space.unlock("battery staple".into()).await.unwrap();
    assert!(three.get("/treasure.txt").await == secret);
}

#[tokio::test(flavor = "multi_thread")]
async fn requests_without_the_token_are_refused() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, false).await;
    pc.put("/a.txt", b"hello").await;
    let port = pc.space.server.port;
    assert_eq!(raw(port, "GET", "/a.txt", "", b"").await.0, 401);
    let wrong = format!("Authorization: Bearer {}\r\n", "0".repeat(64));
    assert_eq!(raw(port, "DELETE", "/a.txt", &wrong, b"").await.0, 401);
    assert_eq!(pc.get("/a.txt").await, b"hello");
}

#[tokio::test(flavor = "multi_thread")]
async fn everyday_file_operations() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, false).await;
    assert_eq!(pc.send("MKCOL", "/Docs", "", b"").await.0, 201);
    assert_eq!(pc.send("PUT", "/Docs/a.txt", "X-OC-Mtime: 1600000000\r\n", b"one").await.0, 201);
    let modified = pc.space.index.read(|t| t.get("/Docs/a.txt").unwrap().modified);
    assert_eq!(modified, 1_600_000_000_000);

    assert_eq!(pc.send("MOVE", "/Docs", "Destination: /Work\r\n", b"").await.0, 201);
    assert_eq!(pc.get("/Work/a.txt").await, b"one");
    assert_eq!(pc.send("COPY", "/Work/a.txt", "Destination: /b.txt\r\n", b"").await.0, 201);
    assert_eq!(tg.messages(None).len(), 1, "copies share the message");

    assert_eq!(pc.send("DELETE", "/Work", "", b"").await.0, 204);
    assert_eq!(tg.messages(None).len(), 1, "the copy still needs it");
    assert_eq!(pc.get("/b.txt").await, b"one");
    assert_eq!(pc.send("DELETE", "/b.txt", "", b"").await.0, 204);
    assert!(tg.messages(None).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_upload_leaves_the_old_file_alone() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, false).await;
    pc.put("/a.txt", b"original").await;

    let mut stream = TcpStream::connect(("127.0.0.1", pc.space.server.port)).await.unwrap();
    let head = format!(
        "PUT /a.txt HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nContent-Length: 5000\r\n\r\n",
        pc.space.server.token
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(b"only a little").await.unwrap();
    stream.shutdown().await.unwrap();
    // The server closes the connection once it has dealt with the broken request.
    let mut answer = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut answer)).await;
    assert_eq!(pc.get("/a.txt").await, b"original");

    tg.offline.store(true, Ordering::Relaxed);
    assert!(pc.put("/a.txt", b"new").await >= 500);
    tg.offline.store(false, Ordering::Relaxed);
    assert_eq!(pc.get("/a.txt").await, b"original");
    assert_eq!(tg.messages(None).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_computers_keep_each_others_changes() {
    let tg = Arc::new(FakeTelegram::default());
    let one = Computer::new(&tg, false).await;
    one.put("/shared.txt", b"v1").await;
    one.space.push().await.unwrap();
    let two = Computer::new(&tg, false).await;
    assert_eq!(two.paths(), ["/shared.txt"]);

    one.put("/from-one.txt", b"1").await;
    two.put("/from-two.txt", b"2").await;
    two.send("DELETE", "/shared.txt", "", b"").await;
    one.space.push().await.unwrap();
    two.space.push().await.unwrap();
    one.space.pull().await.unwrap();
    for pc in [&one, &two] {
        assert_eq!(pc.paths(), ["/from-one.txt", "/from-two.txt"]);
        assert!(!pc.space.has_changes());
    }
    assert_eq!(one.get("/from-two.txt").await, b"2");
    assert_eq!(tg.index_copies(), 1, "old copies are cleaned up");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_local_index_never_overwrites_the_copy_in_telegram() {
    let tg = Arc::new(FakeTelegram::default());
    let Computer { space, dir } = {
        let pc = Computer::new(&tg, false).await;
        pc.put("/keep.txt", b"keep").await;
        pc.space.push().await.unwrap();
        pc
    };
    drop(space);
    for name in ["index.json", "index.bak"] {
        let _ = std::fs::remove_file(dir.path().join(name));
    }

    tg.offline.store(true, Ordering::Relaxed);
    assert!(open(&tg, &dir, false).await.is_err(), "no empty drive while offline");
    tg.offline.store(false, Ordering::Relaxed);

    let pc = Computer { space: open(&tg, &dir, false).await.unwrap(), dir };
    pc.put("/new.txt", b"new").await;
    pc.space.push().await.unwrap();
    assert_eq!(Computer::new(&tg, false).await.paths(), ["/keep.txt", "/new.txt"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn unsaved_changes_survive_a_restart() {
    let tg = Arc::new(FakeTelegram::default());
    let Computer { space, dir } = {
        let pc = Computer::new(&tg, false).await;
        pc.put("/a.txt", b"a").await;
        pc.space.save().unwrap();
        pc
    };
    drop(space);
    let space = open(&tg, &dir, false).await.unwrap();
    assert!(space.has_changes());
    space.push().await.unwrap();
    assert_eq!(Computer::new(&tg, false).await.paths(), ["/a.txt"]);
}

async fn title(tg: &FakeTelegram, chat: &ChatRef) -> Option<String> {
    let all = tg.own_channels(true).await.unwrap();
    all.into_iter().find(|c| c.chat.key() == chat.key()).map(|c| c.title)
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_and_channels_follow_each_other() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, true).await;
    pc.send("MKCOL", "/Trips", "", b"").await;
    assert!(tg.own_channels(true).await.unwrap().is_empty(), "empty folders need no channel");
    let (a, b) = tokio::join!(pc.put("/Trips/a.txt", b"a"), pc.put("/Trips/b.txt", b"b"));
    assert_eq!((a, b), (201, 201));
    pc.put("/root.txt", b"root").await;
    let channels = tg.own_channels(true).await.unwrap();
    assert_eq!(channels.len(), 1, "parallel uploads share one channel");
    let trips = channels[0].chat.clone();
    assert_eq!((tg.messages(Some(&trips)).len(), tg.messages(None).len()), (2, 1));

    // Posted from the phone, in an existing and in a new channel.
    tg.post(Some(&trips), "photo.jpg", "", b"jpg");
    let recipes = tg.create_channel("Recipes: 2026").await.unwrap();
    for i in 0..7 {
        tg.post(Some(&recipes), "soup.pdf", "", &[i]);
    }
    pc.space.refresh_folders().await.unwrap();
    assert!(!pc.paths().iter().any(|p| p.starts_with("/Recipes")), "only chosen channels");
    pc.space.folders.channels(true).await.unwrap();
    pc.space.folders.choose(&[recipes.key()], &[]).await.unwrap();
    pc.space.refresh_folders().await.unwrap();
    pc.space.refresh_folders().await.unwrap();
    assert_eq!(pc.get("/Trips/photo.jpg").await, b"jpg");
    let soups = pc.space.index.read(|t| {
        let folder = t.list("/").into_iter().find(|n| n.name().starts_with("Recipes")).unwrap();
        t.list(&folder.path).len()
    });
    assert_eq!(soups, 7, "every page, no duplicates");

    // Renames go both ways.
    pc.send("MOVE", "/Trips", "Destination: /Travel\r\n", b"").await;
    assert_eq!(title(&tg, &trips).await.as_deref(), Some("Travel"));
    tg.rename_channel(&trips, "Journeys").await.unwrap();
    pc.space.refresh_folders().await.unwrap();
    assert_eq!(pc.get("/Journeys/a.txt").await, b"a");

    // Deleting the folder keeps the channel; deleting the channel removes the folder.
    pc.send("DELETE", "/Journeys", "", b"").await;
    assert!(title(&tg, &trips).await.is_some());
    assert_eq!(names(&tg, &trips), ["photo.jpg"], "only T2Drive's own uploads are deleted");
    pc.space.refresh_folders().await.unwrap();
    assert!(!pc.paths().iter().any(|p| p.starts_with("/Journeys")));
    tg.delete_channel(&recipes);
    pc.space.refresh_folders().await.unwrap();
    assert_eq!(pc.paths(), ["/root.txt"]);

    tg.post(Some(&trips), "late.txt", "", b"late");
    pc.space.folders.choose(&[trips.key()], &[]).await.unwrap();
    pc.space.refresh_folders().await.unwrap();
    assert_eq!(pc.get("/Journeys/late.txt").await, b"late");
    assert_eq!(pc.get("/Journeys/photo.jpg").await, b"jpg");
}

fn names(tg: &FakeTelegram, chat: &ChatRef) -> Vec<String> {
    tg.messages(Some(chat)).into_iter().map(|m| m.name).collect()
}

/// A channel made on the phone with two files in it, already on the drive.
async fn phone_channel(tg: &FakeTelegram, pc: &Computer, title: &str) -> ChatRef {
    let chat = tg.create_channel(title).await.unwrap();
    tg.post(Some(&chat), "one.jpg", "", b"one");
    tg.post(Some(&chat), "two.jpg", "my caption", b"two");
    pc.space.folders.channels(true).await.unwrap();
    pc.space.folders.choose(&[chat.key()], &[]).await.unwrap();
    pc.space.refresh_folders().await.unwrap();
    chat
}

#[tokio::test(flavor = "multi_thread")]
async fn syncing_asks_telegram_for_as_little_as_possible() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, true).await;
    let chats = [phone_channel(&tg, &pc, "A").await, phone_channel(&tg, &pc, "B").await];
    let counts = || (tg.listings.load(Ordering::Relaxed), tg.pages.load(Ordering::Relaxed));
    let (listings, pages) = counts();
    pc.space.refresh_folders().await.unwrap();
    assert_eq!(counts(), (listings, pages), "nothing is new, so there is nothing to read");
    tg.post(Some(&chats[1]), "new.txt", "", b"new");
    pc.space.refresh_folders().await.unwrap();
    assert_eq!(counts(), (listings, pages + 1), "only the channel with a new message");
    assert_eq!(pc.get("/B/new.txt").await, b"new");

    // Known channels are listed, hidden and shown again without any answer from Telegram.
    tg.offline.store(true, Ordering::Relaxed);
    assert_eq!(pc.space.folders.channels(false).await.unwrap().len(), 2);
    assert!(pc.space.folders.channels(true).await.is_err());
    pc.space.folders.choose(&[], &[chats[0].key()]).await.unwrap();
    assert!(!pc.paths().iter().any(|p| p.starts_with("/A")));
    pc.space.folders.choose(&[chats[0].key()], &[]).await.unwrap();
    tg.offline.store(false, Ordering::Relaxed);
    assert_eq!(pc.get("/A/one.jpg").await, b"one");
}

#[tokio::test(flavor = "multi_thread")]
async fn files_the_user_posted_are_never_deleted_from_their_channel() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, true).await;
    let chat = phone_channel(&tg, &pc, "ACC").await;
    assert_eq!(pc.put("/ACC/mine.txt", b"mine").await, 201);
    assert_eq!(names(&tg, &chat).len(), 3);

    assert_eq!(pc.send("DELETE", "/ACC/one.jpg", "", b"").await.0, 204);
    assert_eq!(names(&tg, &chat).len(), 3);
    assert_eq!(pc.send("DELETE", "/ACC", "", b"").await.0, 204);
    assert_eq!(names(&tg, &chat), ["one.jpg", "two.jpg"]);
    pc.space.refresh_folders().await.unwrap();
    assert!(pc.paths().is_empty(), "a deleted folder does not return by itself");
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_channels_come_back_exactly_as_they_were() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, true).await;
    pc.space.enable_encryption("long enough".into()).await.unwrap();
    let chat = phone_channel(&tg, &pc, "ACC").await;
    pc.send("MKCOL", "/ACC/2026", "", b"").await;
    pc.send("MOVE", "/ACC/one.jpg", "Destination: /ACC/2026/first.jpg\r\n", b"").await;
    pc.put("/ACC/2026/secret.txt", b"secret").await;
    pc.put("/other.txt", b"other").await;
    let before = pc.paths();
    let files = pc.space.index.read(|t| t.stats().files);

    pc.space.folders.choose(&[], &[chat.key()]).await.unwrap();
    tg.post(Some(&chat), "late.txt", "", b"late");
    pc.space.refresh_folders().await.unwrap();
    assert_eq!(pc.space.index.read(|t| t.stats().files), 1, "only /other.txt of {files}");
    let (_, listing) = pc.send("PROPFIND", "/", "Depth: 1\r\n", b"").await;
    let listing = String::from_utf8(listing).unwrap();
    assert!(listing.contains("other.txt"));
    assert!(!listing.contains("ACC") && !listing.contains("hidden"), "{listing}");
    let inside = format!("/.t2drive-hidden/{}", chat.key());
    for (method, path) in [("GET", &*inside), ("DELETE", &*inside), ("DELETE", "/.T2DRIVE-hidden")]
    {
        assert_eq!(pc.send(method, path, "", b"").await.0, 403, "{method} {path}");
    }
    assert_eq!(names(&tg, &chat).len(), 4, "nothing was deleted");

    // The choice also reaches other computers, and can be undone there.
    pc.space.push().await.unwrap();
    let two = Computer::new(&tg, true).await;
    two.space.unlock("long enough".into()).await.unwrap();
    let choices = two.space.folders.channels(true).await.unwrap();
    assert_eq!(choices.iter().map(|c| (&*c.title, &c.path)).collect::<Vec<_>>(), [("ACC", &None)]);
    two.space.folders.choose(&[chat.key()], &[]).await.unwrap();
    assert_eq!(two.paths(), before);
    two.space.refresh_folders().await.unwrap();
    assert_eq!(two.get("/ACC/2026/secret.txt").await, b"secret");
    assert_eq!(two.get("/ACC/2026/first.jpg").await, b"one");
    assert_eq!(two.get("/ACC/late.txt").await, b"late");
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_folders_stay_connected_at_any_depth() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, true).await;
    let acc = phone_channel(&tg, &pc, "ACC").await;
    pc.send("MKCOL", "/Work", "", b"").await;
    pc.send("MKCOL", "/Work/Clients", "", b"").await;
    let to = "Destination: /Work/Clients/ACC\r\n";
    assert_eq!(pc.send("MOVE", "/ACC", to, b"").await.0, 201);

    // New files still arrive, and new uploads still go to the same channel.
    tg.post(Some(&acc), "three.jpg", "", b"three");
    pc.space.refresh_folders().await.unwrap();
    assert_eq!(pc.get("/Work/Clients/ACC/three.jpg").await, b"three");
    pc.send("MKCOL", "/Work/Clients/ACC/2026", "", b"").await;
    pc.put("/Work/Clients/ACC/2026/deep.txt", b"deep").await;
    assert_eq!(names(&tg, &acc).last().unwrap(), "deep.txt");
    assert_eq!(title(&tg, &acc).await.as_deref(), Some("ACC"), "moving is not renaming");

    // Files next to it belong to the main folder's own channel.
    pc.put("/Work/plan.txt", b"plan").await;
    let own = tg.own_channels(true).await.unwrap();
    let work = own.iter().find(|c| c.title == "Work").expect("a channel for Work").chat.clone();
    assert_eq!(names(&tg, &work), ["plan.txt"]);

    // Renaming a folder around it, and the channel itself from the phone.
    pc.send("MOVE", "/Work", "Destination: /Jobs\r\n", b"").await;
    tg.rename_channel(&acc, "Accounting").await.unwrap();
    tg.post(Some(&acc), "four.jpg", "", b"four");
    pc.space.refresh_folders().await.unwrap();
    assert_eq!(pc.get("/Jobs/Clients/Accounting/four.jpg").await, b"four");
    assert!(!pc.paths().iter().any(|p| p.starts_with("/Work")), "{:?}", pc.paths());

    // Hiding the outer folder leaves the channel folder inside it alone.
    pc.space.folders.choose(&[], &[work.key()]).await.unwrap();
    assert_eq!(pc.get("/Jobs/Clients/Accounting/one.jpg").await, b"one");
    assert_eq!(pc.send("GET", "/Jobs/plan.txt", "", b"").await.0, 404);
    pc.space.folders.choose(&[work.key()], &[acc.key()]).await.unwrap();
    assert_eq!(pc.get("/Jobs/plan.txt").await, b"plan");
    assert_eq!(pc.send("GET", "/Jobs/Clients/Accounting/one.jpg", "", b"").await.0, 404);
    pc.space.folders.choose(&[], &[work.key()]).await.unwrap();
    pc.space.folders.choose(&[work.key(), acc.key()], &[]).await.unwrap();
    assert_eq!(pc.get("/Jobs/Clients/Accounting/2026/deep.txt").await, b"deep");
    assert_eq!((names(&tg, &acc).len(), names(&tg, &work).len()), (5, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_folder_does_not_mix_with_a_new_one_of_the_same_name() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, true).await;
    let old = phone_channel(&tg, &pc, "ACC").await;
    pc.space.folders.choose(&[], &[old.key()]).await.unwrap();
    pc.put("/ACC/new.txt", b"new").await;
    assert_eq!(names(&tg, &old).len(), 2, "the hidden channel was left alone");
    pc.space.folders.choose(&[old.key()], &[]).await.unwrap();
    assert_eq!(pc.get("/ACC/new.txt").await, b"new");
    assert_eq!(pc.get("/ACC%20(2)/one.jpg").await, b"one");
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_channels_fall_back_to_the_main_channel() {
    let tg = Arc::new(FakeTelegram::default());
    tg.refuse_channels.store(true, Ordering::Relaxed);
    let pc = Computer::new(&tg, true).await;
    assert_eq!(pc.put("/New/a.txt", b"a").await, 201);
    assert_eq!(tg.messages(None).len(), 1);
    assert_eq!(pc.get("/New/a.txt").await, b"a");
}

#[tokio::test(flavor = "multi_thread")]
async fn imported_files_are_never_deleted_from_the_chat() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, false).await;
    for name in ["cat.jpg", "cat.jpg", "notes.pdf", "song.mp3"] {
        tg.post(Some(&ChatRef::Me), name, "", name.as_bytes());
    }
    let import = ImportChat {
        chat: ChatRef::Me,
        title: "Saved Messages".into(),
        kind: ChatKind::Saved,
        enabled: true,
        last_id: 0,
        touched: 1,
    };
    pc.space
        .index
        .update(|t| {
            t.meta.imports.insert("me".into(), import);
            Ok(())
        })
        .unwrap();
    assert_eq!(pc.space.import(|_| {}).await.unwrap(), 4);
    assert_eq!(pc.space.import(|_| {}).await.unwrap(), 0);
    assert_eq!(pc.get("/Telegram/Saved%20Messages/Photos/cat%20(2).jpg").await, b"cat.jpg");

    pc.send("DELETE", "/Telegram/Saved%20Messages/Photos/cat.jpg", "", b"").await;
    assert_eq!(tg.messages(Some(&ChatRef::Me)).len(), 4);
    assert_eq!(pc.space.import(|_| {}).await.unwrap(), 0, "deleted imports do not return");
}

#[tokio::test(flavor = "multi_thread")]
async fn files_deleted_in_telegram_leave_the_drive() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, false).await;
    pc.put("/a.txt", b"a").await;
    pc.put("/b.txt", b"b").await;
    let id = pc.space.index.read(|t| t.get("/a.txt").unwrap().parts()[0].msg);
    tg.delete(None, &[id]).await.unwrap();

    tg.offline.store(true, Ordering::Relaxed);
    assert!(pc.space.remove_missing().await.is_err());
    tg.offline.store(false, Ordering::Relaxed);
    assert_eq!(pc.paths().len(), 2, "a lost connection must not look like deleted files");

    assert_eq!(pc.space.remove_missing().await.unwrap(), 1);
    assert_eq!(pc.paths(), ["/b.txt"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn large_files_are_split_and_joined() {
    let tg = Arc::new(FakeTelegram::default());
    let part = 1 << 20;
    for (len, count) in [(part, 1), (part + 1, 2), (3 * part + 5, 4)] {
        let data = sample(len);
        let target = UploadTarget {
            remote: tg.clone(),
            chat: None,
            key: None,
            path: "/big.iso".into(),
            caption: None,
        };
        let mut upload = Upload::with_part_size(target, Some(len as u64), part as u64);
        for piece in data.chunks(70_001) {
            upload.write(piece.to_vec().into()).await.unwrap();
        }
        assert_eq!(upload.finish().await.unwrap().len(), count);
        let stored = tg.messages(None);
        let stored = &stored[stored.len() - count..];
        let joined: Vec<u8> = stored.iter().flat_map(|m| m.data.to_vec()).collect();
        assert!(joined == data);
        assert_eq!(stored[0].name == "big.iso", count == 1, "{}", stored[0].name);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_readers_download_a_chunk_once() {
    let tg = Arc::new(FakeTelegram::default());
    let pc = Computer::new(&tg, false).await;
    pc.put("/a.bin", &sample(1000)).await;
    futures_util::future::join_all((0..10).map(|_| pc.get("/a.bin"))).await;
    assert_eq!(tg.fetches.load(Ordering::Relaxed), 1);
}
