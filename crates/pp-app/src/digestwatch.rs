//! Background reader of every hosted room's log: keeps one `Digest` per room so the rail can show how many questions
//! wait for the owner (and the tray / a notification can say so) even for rooms that are not open. READ-ONLY.
use crate::backend::{backend, chair_of, HostedTail};
use crate::uistore;
use pp_core::digest::{analyze, dlines, Ask, Digest};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Clone)]
pub struct Snap {
    pub name: String,
    pub digest: Digest,
}

static SNAPS: Mutex<Option<HashMap<String, Snap>>> = Mutex::new(None);

pub fn key(room_id: &str) -> String {
    format!("hosted:{room_id}")
}

pub fn snapshot() -> HashMap<String, Snap> {
    SNAPS.lock().unwrap().clone().unwrap_or_default()
}

/// Open asks the owner has not dismissed.
pub fn live_asks(k: &str, d: &Digest) -> Vec<Ask> {
    d.open_asks
        .iter()
        .filter(|a| !uistore::is_dismissed(k, a.seq))
        .cloned()
        .collect()
}

/// Group key -> number of open (undismissed) questions, rooms with none omitted.
pub fn badges() -> HashMap<String, usize> {
    snapshot()
        .into_iter()
        .filter_map(|(k, s)| {
            Some(live_asks(&k, &s.digest).len())
                .filter(|n| *n > 0)
                .map(|n| (k, n))
        })
        .collect()
}

pub fn rooms_needing_you() -> usize {
    badges().len()
}

pub fn note_for(room_name: &str, a: &Ask) -> (String, String) {
    (format!("{room_name}: needs your input"), a.question.clone())
}

/// Poll loop. The first pass is a baseline (no notification for questions that were already waiting at start-up;
/// they still show as badges). Afterwards each new open question notifies once.
pub async fn run(notifications: bool) {
    let mut tails: HashMap<String, HostedTail> = HashMap::new();
    let mut notified: HashSet<(String, i64)> = HashSet::new();
    let mut first = true;
    loop {
        if let Ok(b) = backend().await {
            if let Ok(rooms) = b.client.groups_list().await {
                let mut next: HashMap<String, Snap> = HashMap::new();
                for r in rooms.iter().filter(|r| r.disbanded_at.is_none()) {
                    let tail = tails
                        .entry(r.room_id.clone())
                        .or_insert_with(|| HostedTail::new(&r.room_id));
                    let _ = tail.advance().await;
                    let d = analyze(&dlines(&tail.lines), chair_of(&r.room_id).as_deref());
                    next.insert(
                        key(&r.room_id),
                        Snap {
                            name: r.name.clone(),
                            digest: d,
                        },
                    );
                }
                tails.retain(|id, _| {
                    rooms
                        .iter()
                        .any(|r| &r.room_id == id && r.disbanded_at.is_none())
                });
                for (k, s) in &next {
                    for a in live_asks(k, &s.digest) {
                        if notified.insert((k.clone(), a.seq)) && !first && notifications {
                            let (t, body) = note_for(&s.name, &a);
                            let _ = tokio::task::spawn_blocking(move || {
                                crate::notifier::show(&t, &body)
                            })
                            .await;
                        }
                    }
                }
                *SNAPS.lock().unwrap() = Some(next);
                first = false;
            }
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}
