//! Persisted bridge state (`state.v1`): one record per binding lineage + ordinals + intents.
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersistedState {
    pub schema_version: u32,
    pub records: BTreeMap<String, BridgeRecord>,
    /// trigger-key signature -> ordinal. A mapping, not a cumulative limit.
    pub ordinals: BTreeMap<String, usize>,
    pub intents: BTreeMap<String, RootIntent>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            schema_version: 1,
            records: BTreeMap::new(),
            ordinals: BTreeMap::new(),
            intents: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Default)]
pub struct Store {
    pub(crate) state: PersistedState,
    /// True when persisted data was unreadable/invalid: callers must treat the bridge as
    /// "recovery needed" (disarmed), never assume there was no prior automation.
    pub load_failed: bool,
}

/// Small capped history of accepted native event ids — storage hygiene, not a product ceiling.
pub const ISSUED_HISTORY_CAP: usize = 256;

impl Store {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Never panics. Invalid / wrong-schema / unparsable input => empty state + `load_failed`.
    pub fn from_json(raw: &str) -> Self {
        let Ok(mut st) = serde_json::from_str::<PersistedState>(raw) else {
            return Self {
                state: PersistedState::default(),
                load_failed: true,
            };
        };
        if st.schema_version != 1 {
            return Self {
                state: PersistedState::default(),
                load_failed: true,
            };
        }
        // A save that never confirmed leaves pending intents unresolved: mark unknown so callers HOLD.
        for it in st.intents.values_mut() {
            if it.outcome == RootOutcome::Pending {
                it.outcome = RootOutcome::Unknown;
            }
        }
        for rec in st.records.values_mut() {
            if let Some(o) = rec.outstanding_root.as_mut() {
                if o.outcome == RootOutcome::Pending {
                    o.outcome = RootOutcome::Unknown;
                }
            }
        }
        Self {
            state: st,
            load_failed: false,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.state).expect("state serializes")
    }

    pub fn record(&self, b: &Binding) -> Option<&BridgeRecord> {
        self.state.records.get(&b.lineage())
    }

    pub fn record_mut(&mut self, b: &Binding) -> Option<&mut BridgeRecord> {
        self.state.records.get_mut(&b.lineage())
    }

    pub fn all_records(&self) -> impl Iterator<Item = &BridgeRecord> {
        self.state.records.values()
    }

    /// New binding => fresh record. Never carries cursors/goals/targets/roots from another binding.
    pub fn create_record(
        &mut self,
        b: &Binding,
        goal_id: &str,
        board: &str,
        chair: &str,
        boundary: i64,
        now: i64,
    ) {
        self.state.records.insert(
            b.lineage(),
            BridgeRecord {
                observer: None,
                schema_version: 1,
                binding: b.clone(),
                goal_id: goal_id.into(),
                board: board.into(),
                chair_member_id: chair.into(),
                armed: false,
                disarm_reason: Some(DisarmReason::Initial),
                arming_boundary_seq: boundary,
                room_cursor: boundary,
                room_authority: None,
                board_cursor: 0,
                target: None,
                latest_human_seq: boundary,
                latest_stop_seq: 0,
                issued_native_event_ids: vec![],
                outstanding_root: None,
                enrolled_task_ids: vec![],
                enrolled_from: None,
                adopted_task_ids: vec![],
                ignored_native_tasks: vec![],
                released_cards: vec![],
                stuck_notified: vec![],
                requests_told: vec![],
                pending_terminals: vec![],
                pending_board_events: vec![],
                stop_hold: false,
                no_change_wait: None,
                last_error: None,
                updated_at: now,
                rounds_granted: None,
                trouble_ack_seq: 0,
            },
        );
    }

    pub fn accepted_roots_for_goal(&self, goal_id: &str) -> usize {
        self.state
            .intents
            .values()
            .filter(|i| i.trigger_key.goal_id == goal_id && i.outcome == RootOutcome::Accepted)
            .count()
    }

    /// Deterministic dedupe: the same trigger key always yields the same intent / ordinal /
    /// client event id, so duplicate source delivery can never mint a second logical root.
    pub fn intent_for(&mut self, key: &TriggerKey, text: &str, now: i64) -> (RootIntent, bool) {
        let sig = key.signature();
        if let Some(existing) = self.state.intents.get(&sig) {
            return (existing.clone(), false);
        }
        let ordinal = self.state.ordinals.len() + 1;
        self.state.ordinals.insert(sig.clone(), ordinal);
        let id = root_id(&key.goal_id, ordinal);
        let intent = RootIntent {
            trigger_key: key.clone(),
            client_event_id: id.clone(),
            native_event_id: None,
            thread_id: id,
            root_seq: None,
            reason: key.reason,
            target_through_human_seq: key.target_through_human_seq,
            payload_digest: digest(text),
            outcome: RootOutcome::Pending,
            text: text.into(),
            created_at: now,
        };
        self.state.intents.insert(sig, intent.clone());
        (intent, true)
    }

    /// Apply `f` to the stored intent AND to the record's outstanding copy (kept in lock-step).
    pub fn update_intent(
        &mut self,
        b: &Binding,
        client_event_id: &str,
        f: impl Fn(&mut RootIntent),
    ) {
        for it in self.state.intents.values_mut() {
            if it.client_event_id == client_event_id {
                f(it);
            }
        }
        if let Some(rec) = self.record_mut(b) {
            if let Some(o) = rec.outstanding_root.as_mut() {
                if o.client_event_id == client_event_id {
                    f(o);
                }
            }
        }
    }

    pub fn record_issued(&mut self, b: &Binding, native_event_id: &str) {
        if let Some(rec) = self.record_mut(b) {
            if !rec
                .issued_native_event_ids
                .iter()
                .any(|i| i == native_event_id)
            {
                rec.issued_native_event_ids.push(native_event_id.into());
                if rec.issued_native_event_ids.len() > ISSUED_HISTORY_CAP {
                    rec.issued_native_event_ids.remove(0);
                }
            }
        }
    }

    /// native-id / client-id -> intent, restricted to this lineage.
    pub fn issued_root_map(&self, b: &Binding) -> HashMap<String, RootIntent> {
        let lineage = b.lineage();
        let mut m = HashMap::new();
        if self.record(b).is_none() {
            return m;
        }
        for it in self.state.intents.values() {
            if it.trigger_key.binding_lineage != lineage {
                continue;
            }
            if let Some(n) = &it.native_event_id {
                m.insert(n.clone(), it.clone());
            }
            m.insert(it.client_event_id.clone(), it.clone());
        }
        m
    }

    pub fn discard_binding(&mut self, b: &Binding) {
        self.state.records.remove(&b.lineage());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{binding, intent};

    fn key(reason: RootReason, ids: &[&str]) -> TriggerKey {
        TriggerKey {
            binding_lineage: binding().lineage(),
            goal_id: "g".into(),
            reason,
            source_event_ids: ids.iter().map(|s| s.to_string()).collect(),
            target_through_human_seq: 1,
        }
    }

    #[test]
    fn same_trigger_key_returns_the_same_intent() {
        let mut s = Store::empty();
        let (a, new_a) = s.intent_for(&key(RootReason::BoardResult, &["x"]), "t", 1);
        let (b, new_b) = s.intent_for(
            &key(RootReason::BoardResult, &["x"]),
            "other text ignored",
            2,
        );
        assert!(new_a && !new_b);
        assert_eq!(a, b);
        assert_eq!(a.client_event_id, "pp-g-1");
        assert_eq!(a.thread_id, a.client_event_id);
    }

    #[test]
    fn five_hundred_distinct_triggers_mint_five_hundred_ids_no_cap() {
        let mut s = Store::empty();
        let mut ids = std::collections::HashSet::new();
        for i in 0..500 {
            let (it, new) =
                s.intent_for(&key(RootReason::BoardResult, &[&format!("e{i}")]), "t", i);
            assert!(new);
            ids.insert(it.client_event_id);
        }
        assert_eq!(ids.len(), 500);
    }

    #[test]
    fn invalid_or_wrong_schema_loads_as_recovery_needed() {
        assert!(Store::from_json("{not json").load_failed);
        assert!(
            Store::from_json(r#"{"schema_version":2,"records":{},"ordinals":{},"intents":{}}"#)
                .load_failed
        );
        let ok = Store::from_json(&Store::empty().to_json());
        assert!(!ok.load_failed);
    }

    #[test]
    fn pending_outcomes_become_unknown_after_reload() {
        let mut s = Store::empty();
        let b = binding();
        s.create_record(&b, "g", "", "m", 0, 1);
        let (it, _) = s.intent_for(&key(RootReason::BoardResult, &["x"]), "t", 1);
        s.record_mut(&b).unwrap().outstanding_root = Some(it);
        let r = Store::from_json(&s.to_json());
        assert_eq!(
            r.record(&b)
                .unwrap()
                .outstanding_root
                .as_ref()
                .unwrap()
                .outcome,
            RootOutcome::Unknown
        );
        assert!(r
            .state
            .intents
            .values()
            .all(|i| i.outcome == RootOutcome::Unknown));
    }

    #[test]
    fn update_intent_keeps_store_and_record_in_lock_step() {
        let mut s = Store::empty();
        let b = binding();
        s.create_record(&b, "g", "", "m", 0, 1);
        let (it, _) = s.intent_for(&key(RootReason::BoardResult, &["x"]), "t", 1);
        let cid = it.client_event_id.clone();
        s.record_mut(&b).unwrap().outstanding_root = Some(it);
        s.update_intent(&b, &cid, |i| i.outcome = RootOutcome::Accepted);
        assert_eq!(
            s.record(&b)
                .unwrap()
                .outstanding_root
                .as_ref()
                .unwrap()
                .outcome,
            RootOutcome::Accepted
        );
        assert!(s
            .state
            .intents
            .values()
            .all(|i| i.outcome == RootOutcome::Accepted));
    }

    #[test]
    fn issued_history_is_capped_but_dedupes() {
        let mut s = Store::empty();
        let b = binding();
        s.create_record(&b, "g", "", "m", 0, 1);
        for i in 0..(ISSUED_HISTORY_CAP + 10) {
            s.record_issued(&b, &format!("e{i}"));
        }
        s.record_issued(&b, "e50"); // duplicate is a no-op
        let r = s.record(&b).unwrap();
        assert_eq!(r.issued_native_event_ids.len(), ISSUED_HISTORY_CAP);
        assert_eq!(r.issued_native_event_ids[0], "e10");
    }

    #[test]
    fn issued_root_map_is_scoped_to_the_lineage() {
        let mut s = Store::empty();
        let b = binding();
        s.create_record(&b, "g", "", "m", 0, 1);
        let mut it = intent("g", "user:abc", 1);
        s.state.intents.insert("sig".into(), it.clone());
        it.trigger_key.binding_lineage = "other-lineage".into();
        it.native_event_id = Some("user:zzz".into());
        s.state.intents.insert("sig2".into(), it);
        let m = s.issued_root_map(&b);
        assert!(m.contains_key("user:abc") && !m.contains_key("user:zzz"));
    }

    #[test]
    fn two_bindings_never_share_records() {
        let mut s = Store::empty();
        let a = binding();
        let mut b = binding();
        b.room_id = "room-2".into();
        s.create_record(&a, "ga", "", "m", 5, 1);
        s.create_record(&b, "gb", "", "m", 0, 1);
        s.record_mut(&a).unwrap().room_cursor = 99;
        assert_eq!(s.record(&b).unwrap().room_cursor, 0);
        assert_eq!(s.record(&b).unwrap().goal_id, "gb");
    }
}
