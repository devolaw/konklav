//! Process-wide handle on the owner's reading state (`ui-state.json`). Keys are group keys (`hosted:<room_id>`).
use crate::backend::data_dir;
use pp_daemon::uistate::{self, UiState};
use std::sync::Mutex;

static UI: Mutex<Option<UiState>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut UiState) -> R) -> R {
    let mut g = UI.lock().unwrap();
    let s = g.get_or_insert_with(|| uistate::load(&data_dir()));
    f(s)
}

fn persist() {
    let snapshot = with(|s| s.clone());
    if let Err(e) = snapshot.save(&data_dir()) {
        eprintln!("ui-state.json not saved: {e}");
    }
}

pub fn last_seen(key: &str) -> i64 {
    with(|s| s.last_seen(key))
}

pub fn mark_seen(key: &str, seq: i64) {
    if with(|s| s.mark_seen(key, seq)) {
        persist();
    }
}

pub fn dismiss(key: &str, ask_seq: i64) {
    if with(|s| s.dismiss(key, ask_seq)) {
        persist();
    }
}

pub fn forget(key: &str) {
    if with(|s| s.forget(key)) {
        persist();
    }
}

pub fn default_board(key: &str) -> String {
    with(|s| s.default_board(key))
}

pub fn set_default_board(key: &str, board: &str) {
    if with(|s| s.set_default_board(key, board)) {
        persist();
    }
}

pub fn is_dismissed(key: &str, ask_seq: i64) -> bool {
    with(|s| s.is_dismissed(key, ask_seq))
}
