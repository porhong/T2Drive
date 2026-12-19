//! The log files, which the log plugin keeps open while T2Drive runs.

use std::{
    fs::{self, DirEntry, OpenOptions},
    io,
    path::Path,
};

pub const NAME: &str = "t2drive";

fn files(dir: &Path) -> impl Iterator<Item = DirEntry> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(NAME))
}

pub fn size(dir: &Path) -> u64 {
    // Asks the files themselves: Windows updates the sizes in a folder listing late.
    files(dir).filter_map(|entry| fs::metadata(entry.path()).ok()).map(|meta| meta.len()).sum()
}

/// Empties the current log and deletes older ones.
pub fn clear(dir: &Path) -> io::Result<()> {
    log::logger().flush();
    let current = format!("{NAME}.log");
    for entry in files(dir) {
        if entry.file_name().to_string_lossy() == current {
            // Deleting it would leave the plugin writing to a file nobody can see.
            OpenOptions::new().write(true).truncate(true).open(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn the_log_can_be_cleared_while_it_is_being_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t2drive.log");
        for other in ["t2drive_2026-01-01.log", "unrelated.txt"] {
            fs::write(dir.path().join(other), b"old").unwrap();
        }
        // Opened the way the log plugin does it.
        let mut open = OpenOptions::new().create(true).append(true).open(&path).unwrap();
        open.write_all(b"before\n").unwrap();
        assert_eq!(size(dir.path()), 10);

        clear(dir.path()).unwrap();
        assert_eq!(size(dir.path()), 0);
        open.write_all(b"after\n").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"after\n");
        assert!(!dir.path().join("t2drive_2026-01-01.log").exists());
        assert!(dir.path().join("unrelated.txt").exists());
    }
}
