//! Shows the local WebDAV server as a Windows drive, using rclone on top of WinFsp.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::{oneshot, watch},
};

use crate::{Error, Result};

const START_TIMEOUT: Duration = Duration::from_secs(30);

pub struct MountOptions {
    pub rclone: PathBuf,
    pub letter: char,
    pub port: u16,
    pub token: String,
    pub cache_dir: PathBuf,
    /// Size of the local write cache, or `None` to upload directly.
    pub disk_cache_gb: Option<u32>,
}

/// A mounted drive. Dropping it unmounts.
pub struct Mount {
    stop: Option<oneshot::Sender<()>>,
    exited: watch::Receiver<bool>,
}

impl Mount {
    pub async fn start(options: MountOptions) -> Result<Self> {
        if !winfsp_installed() {
            return Err(Error::WinFspMissing);
        }
        let letter = options.letter;
        if drive_exists(letter) {
            return Err(Error::Mount(format!(
                "Drive {letter}: is already in use. Choose another letter in Settings."
            )));
        }
        let mut child = command(&options)?.spawn().map_err(|e| {
            Error::Mount(format!("rclone could not be started ({e}). Reinstall T2Drive."))
        })?;
        job::attach(&child);

        let (last_line, lines) = watch::channel(String::new());
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    tracing::info!(target: "rclone", "{line}");
                    last_line.send_replace(line);
                }
            });
        }

        let deadline = tokio::time::Instant::now() + START_TIMEOUT;
        while !drive_exists(letter) {
            if let Some(status) = child.try_wait()? {
                let reason = lines.borrow().clone();
                return Err(Error::Mount(format!("The drive did not start ({status}). {reason}")));
            }
            if tokio::time::Instant::now() > deadline {
                let _ = child.kill().await;
                return Err(Error::Mount("The drive took too long to appear. Try again.".into()));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        let (stop, stopped) = oneshot::channel();
        let (exit, exited) = watch::channel(false);
        tokio::spawn(async move {
            tokio::select! {
                _ = child.wait() => {}
                _ = stopped => { let _ = child.kill().await; }
            }
            exit.send_replace(true);
        });
        Ok(Self { stop: Some(stop), exited })
    }

    /// Resolves once the drive is gone, for any reason.
    pub fn exited(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut exited = self.exited.clone();
        async move {
            let _ = exited.wait_for(|gone| *gone).await;
        }
    }

    pub fn has_exited(&self) -> bool {
        *self.exited.borrow()
    }

    pub async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        self.exited().await;
    }
}

fn command(options: &MountOptions) -> Result<Command> {
    std::fs::create_dir_all(&options.cache_dir)?;
    let mut cmd = Command::new(&options.rclone);
    cmd.arg("mount").arg("T2DRIVE:").arg(format!("{}:", options.letter)).args([
        "--config=NUL",
        "--volname=T2Drive",
        "--dir-cache-time=5s",
        "--poll-interval=0",
        "--vfs-read-chunk-size=8M",
        "--vfs-read-chunk-size-limit=128M",
        "--buffer-size=1M",
        "--timeout=2h",
        "--contimeout=30s",
        "--low-level-retries=3",
        "--transfers=2",
        "--no-checksum",
        "--log-level=NOTICE",
        "-o",
        "FileSystemName=T2Drive",
    ]);
    match options.disk_cache_gb {
        Some(gb) => cmd
            .args(["--vfs-cache-mode=full", "--vfs-cache-max-age=168h", "--vfs-write-back=3s"])
            .arg(format!("--vfs-cache-max-size={gb}G")),
        None => cmd.arg("--vfs-cache-mode=off"),
    };
    // Passing the remote through the environment keeps the token out of the process list, and the
    // fixed name lets unfinished cached uploads resume after a restart.
    cmd.envs(remote_env(options.port, &options.token))
        .env("RCLONE_CACHE_DIR", &options.cache_dir)
        .env("RCLONE_TEMP_DIR", &options.cache_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(cmd)
}

/// Describes the local server to rclone as the remote `T2DRIVE:`.
pub fn remote_env(port: u16, token: &str) -> [(&'static str, String); 4] {
    [
        ("RCLONE_CONFIG_T2DRIVE_TYPE", "webdav".into()),
        // Makes rclone send each file's modification time along with it.
        ("RCLONE_CONFIG_T2DRIVE_VENDOR", "owncloud".into()),
        ("RCLONE_CONFIG_T2DRIVE_URL", format!("http://127.0.0.1:{port}/")),
        ("RCLONE_CONFIG_T2DRIVE_BEARER_TOKEN", token.into()),
    ]
}

/// Number of files that so far exist only in rclone's disk cache.
pub fn waiting_uploads(cache_dir: &Path) -> usize {
    #[derive(serde::Deserialize)]
    struct Meta {
        #[serde(rename = "Dirty")]
        dirty: bool,
    }
    let mut waiting = 0;
    let mut folders = vec![cache_dir.join("vfsMeta")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if std::fs::read(&path)
                .is_ok_and(|data| serde_json::from_slice::<Meta>(&data).is_ok_and(|m| m.dirty))
            {
                waiting += 1;
            }
        }
    }
    waiting
}

pub fn winfsp_installed() -> bool {
    ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(std::env::var_os)
        .any(|root| PathBuf::from(root).join("WinFsp").join("bin").join("winfsp-x64.dll").exists())
}

/// Drive letters in use. This never touches the drives, so it cannot block on our own mount.
#[cfg(windows)]
fn used_letters() -> u32 {
    // SAFETY: takes no arguments and only returns a bit mask.
    unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() }
}

#[cfg(not(windows))]
fn used_letters() -> u32 {
    0
}

pub fn drive_exists(letter: char) -> bool {
    let bit = letter as u32 - 'A' as u32;
    used_letters() & (1 << bit) != 0
}

pub fn free_letters() -> Vec<char> {
    ('D'..='Z').filter(|l| !drive_exists(*l)).collect()
}

/// Ties child processes to this one, so a crash never leaves a dead drive behind.
#[cfg(windows)]
mod job {
    use std::sync::OnceLock;

    use tokio::process::Child;
    use windows::{
        Win32::{
            Foundation::HANDLE,
            System::JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
        },
        core::PCWSTR,
    };

    struct Job(HANDLE);
    // SAFETY: a job handle can be used from any thread and is never closed before exit.
    unsafe impl Send for Job {}
    // SAFETY: see above.
    unsafe impl Sync for Job {}

    pub fn attach(child: &Child) {
        static JOB: OnceLock<Option<Job>> = OnceLock::new();
        let (Some(job), Some(process)) = (JOB.get_or_init(create), child.raw_handle()) else {
            return;
        };
        // SAFETY: both handles are open for the duration of the call.
        if let Err(e) = unsafe { AssignProcessToJobObject(job.0, HANDLE(process)) } {
            tracing::warn!("rclone is not tied to T2Drive: {e}");
        }
    }

    fn create() -> Option<Job> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `limits` matches the information class and outlives the call.
        unsafe {
            let job = CreateJobObjectW(None, PCWSTR::null()).ok()?;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
            .ok()?;
            Some(Job(job))
        }
    }
}

#[cfg(not(windows))]
mod job {
    pub fn attach(_: &tokio::process::Child) {}
}
