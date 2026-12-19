//! Live list of uploads and downloads for the UI.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::watch;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub id: u64,
    pub name: String,
    pub direction: Direction,
    pub done: u64,
    pub total: Option<u64>,
}

#[derive(Default)]
struct Inner {
    next: AtomicU64,
    active: Mutex<BTreeMap<u64, Transfer>>,
    changed: watch::Sender<()>,
}

#[derive(Clone, Default)]
pub struct Transfers(Arc<Inner>);

impl Transfers {
    pub fn start(&self, direction: Direction, name: &str, total: Option<u64>) -> TransferGuard {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        let transfer = Transfer { id, name: name.to_owned(), direction, done: 0, total };
        self.0.active.lock().insert(id, transfer);
        self.0.changed.send_replace(());
        TransferGuard { id, owner: self.clone() }
    }

    pub fn list(&self) -> Vec<Transfer> {
        self.0.active.lock().values().cloned().collect()
    }

    pub fn uploading(&self) -> bool {
        self.0.active.lock().values().any(|t| t.direction == Direction::Upload)
    }

    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.0.changed.subscribe()
    }
}

/// Removes its transfer from the list when dropped.
pub struct TransferGuard {
    id: u64,
    owner: Transfers,
}

impl TransferGuard {
    pub fn add(&self, bytes: u64) {
        if let Some(t) = self.owner.0.active.lock().get_mut(&self.id) {
            t.done += bytes;
        }
        self.owner.0.changed.send_replace(());
    }
}

impl Drop for TransferGuard {
    fn drop(&mut self) {
        self.owner.0.active.lock().remove(&self.id);
        self.owner.0.changed.send_replace(());
    }
}
