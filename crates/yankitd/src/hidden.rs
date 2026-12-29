//! Hidden groups (see `yankit_store::hidden`). They appear while the password
//! for locked entries is known; else every answer is that of a history
//! without them.

use serde_json::Value;
use yankit_proto::{
    CountResult, DaemonEvent, Entry, GroupInfo, GroupMoveParams, GroupNameParams, GroupRemoveParams, GroupsResult, ListParams,
    ListResult, RpcError, method,
};
use yankit_store::is_hidden_id;

use crate::daemon::Daemon;

/// The ids of hidden entries that a request names.
fn hidden_ids(p: &Value) -> impl Iterator<Item = i64> {
    let ids = |k: &str| p.get(k).into_iter().flat_map(|v| v.as_array().map_or(std::slice::from_ref(v), Vec::as_slice));
    ["id", "ids", "to", "a", "b", "entry"].into_iter().flat_map(ids).filter_map(Value::as_i64).filter(|id| is_hidden_id(*id))
}

impl Daemon {
    /// Only some methods know hidden entries. The others would say that there
    /// is no such entry, which puzzles someone who sees it.
    pub(crate) fn check_hidden(&self, m: &str, p: &Value) -> Result<(), RpcError> {
        let known = matches!(m, method::LIST | method::GET | method::READ | method::ACTIVATE | method::PASTE | method::DELETE | method::LOCKS_READ | method::GROUPS_MOVE);
        if known || hidden_ids(p).next().is_none() || !self.locks_open() {
            return Ok(());
        }
        Err(RpcError::new(RpcError::INVALID_PARAMS, "this entry is in a hidden group; move it back to the history first"))
    }

    pub(crate) async fn groups(&self) -> Result<GroupsResult, RpcError> {
        // Not a use: windows ask by themselves.
        let key = self.peek_key()?;
        Ok(GroupsResult { groups: self.db(move |s| s.hidden_groups(&key)).await? })
    }

    pub(crate) async fn add_group(&self, p: GroupNameParams) -> Result<GroupInfo, RpcError> {
        let key = self.vault_key()?;
        let g = self.db(move |s| s.add_group(&p.name, &key)).await?;
        self.emit(DaemonEvent::GroupsChanged);
        Ok(g)
    }

    pub(crate) async fn rename_group(&self, p: GroupNameParams) -> Result<GroupsResult, RpcError> {
        let id = p.id.ok_or_else(|| RpcError::new(RpcError::INVALID_PARAMS, "which group?"))?;
        let key = self.vault_key()?;
        self.db(move |s| s.rename_group(id, &p.name, &key)).await?;
        self.emit(DaemonEvent::GroupsChanged);
        self.groups().await
    }

    pub(crate) async fn remove_group(&self, p: GroupRemoveParams) -> Result<CountResult, RpcError> {
        let key = self.vault_key()?;
        let (count, undo) = self.db(move |s| s.remove_group(p.id, p.delete, &key)).await?;
        self.emit(DaemonEvent::GroupsChanged);
        if !p.delete && count > 0 {
            self.emit(DaemonEvent::HistoryChanged);
        }
        self.wake_trash(undo);
        Ok(CountResult { count, undo })
    }

    pub(crate) async fn move_to_group(&self, p: GroupMoveParams) -> Result<CountResult, RpcError> {
        let key = self.vault_key()?;
        let (hidden, shown): (Vec<i64>, Vec<i64>) = p.ids.into_iter().partition(|id| is_hidden_id(*id));
        let count = match p.group {
            None => {
                let back = self.db(move |s| s.reveal(&hidden, &key)).await?;
                if !back.is_empty() {
                    self.emit(DaemonEvent::HistoryChanged);
                }
                back.len() as u64
            }
            Some(group) => {
                let ids = shown.clone();
                let done = self.db(move |s| Ok((s.hide(&ids, group, &key)?.len() as u64, s.regroup(&hidden, group, &key)?))).await;
                // Also after an error: they may be hidden, and only cleaning up failed.
                let gone = self
                    .db(move |s| {
                        let mut gone = Vec::new();
                        for id in shown {
                            if s.summary(id)?.is_none() {
                                gone.push(id);
                            }
                        }
                        Ok(gone)
                    })
                    .await?;
                if !gone.is_empty() {
                    self.removed(gone)?;
                }
                let (a, b) = done?;
                a + b
            }
        };
        self.emit(DaemonEvent::GroupsChanged);
        Ok(CountResult { count, undo: false })
    }

    pub(crate) async fn list_hidden(&self, group: i64, p: ListParams) -> Result<ListResult, RpcError> {
        let key = self.peek_key()?;
        self.db(move |s| s.list_hidden(group, &p, &key)).await
    }

    /// `None` also while the password is not known.
    pub(crate) async fn get_hidden(&self, id: i64) -> Result<Option<Entry>, RpcError> {
        let Ok(key) = self.peek_key() else { return Ok(None) };
        self.db(move |s| s.get_hidden(id, &key)).await
    }

    pub(crate) async fn read_hidden(&self, id: i64, mime: &str) -> Result<Option<yankit_store::RepData>, RpcError> {
        let Ok(key) = self.peek_key() else { return Ok(None) };
        let mime = mime.to_owned();
        self.db(move |s| s.hidden_rep(id, &mime, &key)).await
    }

    /// Delete the hidden entries among `ids`; returns those that existed.
    pub(crate) async fn delete_hidden(&self, ids: Vec<i64>) -> Result<(Vec<i64>, bool), RpcError> {
        let Ok(key) = self.peek_key() else { return Ok((Vec::new(), false)) };
        let done = self.db(move |s| s.trash_hidden(&ids, &key)).await?;
        if !done.0.is_empty() {
            self.emit(DaemonEvent::GroupsChanged);
        }
        Ok(done)
    }
}
