//! Brings files that are already in Telegram onto the drive, without copying them.

use serde::Serialize;

use crate::{
    Result,
    index::{ImportChat, Index, Part},
    names::{IMPORT_ROOT, category, join, safe_name},
    remote::Remote,
};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProgress {
    pub chat: String,
    pub found: usize,
}

/// Imports new files from every selected chat. Returns how many were added.
///
/// Progress is saved after every page, so an interrupted import continues where it stopped.
pub async fn run(
    index: &Index,
    remote: &dyn Remote,
    mut progress: impl FnMut(ImportProgress),
) -> Result<usize> {
    let chats: Vec<ImportChat> =
        index.read(|t| t.meta.imports.values().filter(|c| c.enabled).cloned().collect());
    let mut found = 0;
    for chat in chats {
        let id = chat.chat.key();
        let folder = join(IMPORT_ROOT, &safe_name(&chat.title, "Chat"));
        let mut after = chat.last_id;
        progress(ImportProgress { chat: chat.title.clone(), found });
        loop {
            let page = remote.media_page(&chat.chat, after).await?;
            if page.last_id > after {
                after = page.last_id;
                found += index.update(|t| {
                    let used = t.used_messages();
                    let mut added = 0;
                    for item in page.items.into_iter().filter(|i| !i.clip) {
                        let part = Part {
                            chat: Some(chat.chat.clone()),
                            msg: item.id,
                            size: item.size,
                            // The message belongs to the conversation, so never delete it.
                            owned: false,
                            salt: None,
                        };
                        if used.contains(&part.message().key()) {
                            continue;
                        }
                        let dir = join(&folder, category(&item.name, &item.mime));
                        t.mkdir_all(&dir)?;
                        let name = safe_name(&item.name, &format!("file_{}", item.id));
                        let path = t.free_path(&join(&dir, &name));
                        t.put_file(&path, item.size, vec![part], Some(item.date))?;
                        added += 1;
                    }
                    if let Some(saved) = t.meta.imports.get_mut(&id) {
                        saved.last_id = saved.last_id.max(after);
                    }
                    Ok(added)
                })?;
                progress(ImportProgress { chat: chat.title.clone(), found });
            }
            if page.done {
                break;
            }
        }
    }
    Ok(found)
}
