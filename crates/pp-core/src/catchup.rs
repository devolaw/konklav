//! Room-log catch-up accumulator: validates each `groups.log` page and refuses to present a
//! partial read as a reconciled tail (Sentinel round-5: the cursor only ever advances to the
//! last event actually consumed).
use crate::model::RoomAuthorityRef;
use pp_contracts::{LogPage, RoomEvent};

/// Page-count guard — a loop guard against a pathological source, not a product cap.
pub const MAX_PAGES: usize = 50;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PageError {
    #[error("Malformed room page / cursor regression")]
    Malformed,
    #[error("Room authority changed — recovery needed, no cursor reset")]
    AuthorityChanged,
    #[error("Malformed or foreign room fact")]
    ForeignFact,
    #[error("Room page cursor does not identify the consumed tail")]
    CursorMismatch,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatchUpRead {
    pub events: Vec<RoomEvent>,
    pub cursor: i64,
    pub latest_seq: i64,
    pub has_more: bool,
    /// true ONLY when paging reached the tail (`has_more == false`).
    pub complete: bool,
    pub authority: Option<RoomAuthorityRef>,
}

#[derive(Debug)]
pub struct CatchUpAcc {
    room_id: String,
    cursor: i64,
    latest_seq: i64,
    has_more: bool,
    complete: bool,
    stalled: bool,
    pages: usize,
    authority: Option<RoomAuthorityRef>,
    events: Vec<RoomEvent>,
}

impl CatchUpAcc {
    pub fn new(room_id: &str, cursor: i64, authority: Option<RoomAuthorityRef>) -> Self {
        Self {
            room_id: room_id.into(),
            cursor,
            latest_seq: cursor,
            has_more: false,
            complete: false,
            stalled: false,
            pages: 0,
            authority,
            events: vec![],
        }
    }

    /// Cursor to request next.
    pub fn cursor(&self) -> i64 {
        self.cursor
    }

    /// Whether another page should be requested.
    pub fn wants_more(&self) -> bool {
        !self.complete && !self.stalled && self.pages < MAX_PAGES
    }

    pub fn push(&mut self, page: &LogPage) -> Result<(), PageError> {
        self.pages += 1;
        let auth = page.authority.as_ref().ok_or(PageError::Malformed)?;
        if page.latest_seq < self.cursor {
            return Err(PageError::Malformed);
        }
        if let Some(a) = &self.authority {
            if a.gateway_id != auth.gateway_id || a.epoch != auth.epoch {
                return Err(PageError::AuthorityChanged);
            }
        }
        let authority = RoomAuthorityRef { gateway_id: auth.gateway_id.clone(), epoch: auth.epoch };
        let mut consumed = self.cursor;
        for ev in &page.events {
            let epoch_ok = ev.authority_epoch.is_none_or(|e| e == authority.epoch);
            if ev.room_id != self.room_id || ev.seq <= consumed || ev.event_id.is_empty() || !epoch_ok {
                return Err(PageError::ForeignFact);
            }
            consumed = ev.seq;
        }
        if page.cursor != consumed
            || page.cursor > page.latest_seq
            || (!page.has_more && page.cursor != page.latest_seq)
        {
            return Err(PageError::CursorMismatch);
        }
        self.authority = Some(authority);
        self.events.extend(page.events.iter().cloned());
        self.latest_seq = page.latest_seq;
        self.has_more = page.has_more;
        self.cursor = page.cursor;
        if !page.has_more {
            self.complete = true;
        } else if page.events.is_empty() {
            // has_more but nothing consumed: the cursor cannot advance — stop as PARTIAL.
            self.stalled = true;
        }
        Ok(())
    }

    pub fn finish(self) -> CatchUpRead {
        CatchUpRead {
            events: self.events,
            cursor: self.cursor,
            latest_seq: self.latest_seq,
            has_more: self.has_more,
            complete: self.complete,
            authority: self.authority,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;
    use pp_contracts::RoomAuthority;

    fn page(events: Vec<RoomEvent>, cursor: i64, latest: i64, has_more: bool) -> LogPage {
        LogPage { events, cursor, latest_seq: latest, has_more, authority: Some(RoomAuthority { gateway_id: "g".into(), epoch: 1 }) }
    }

    #[test]
    fn single_complete_page() {
        let mut a = CatchUpAcc::new("room-1", 0, None);
        a.push(&page(vec![user_msg(1, "a", "x"), user_msg(2, "b", "y")], 2, 2, false)).unwrap();
        assert!(!a.wants_more());
        let r = a.finish();
        assert!(r.complete && r.cursor == 2 && r.events.len() == 2);
    }

    #[test]
    fn multi_page_advances_cursor_only_to_consumed() {
        let mut a = CatchUpAcc::new("room-1", 0, None);
        a.push(&page(vec![user_msg(1, "a", "x")], 1, 5, true)).unwrap();
        assert!(a.wants_more() && a.cursor() == 1);
        a.push(&page(vec![user_msg(5, "e", "z")], 5, 5, false)).unwrap();
        assert!(a.finish().complete);
    }

    #[test]
    fn has_more_with_no_events_is_a_partial_stall_never_complete() {
        let mut a = CatchUpAcc::new("room-1", 0, None);
        a.push(&page(vec![user_msg(1, "a", "x")], 1, 9, true)).unwrap();
        a.push(&page(vec![], 1, 9, true)).unwrap();
        assert!(!a.wants_more());
        let r = a.finish();
        assert!(!r.complete);
        assert_eq!(r.cursor, 1, "cursor stays at the last consumed event, not the absolute tail");
        assert_eq!(r.latest_seq, 9);
    }

    #[test]
    fn page_guard_stops_as_partial() {
        let mut a = CatchUpAcc::new("room-1", 0, None);
        for i in 1..=(MAX_PAGES as i64) {
            assert!(a.wants_more());
            a.push(&page(vec![user_msg(i, &format!("e{i}"), "x")], i, 10_000, true)).unwrap();
        }
        assert!(!a.wants_more());
        assert!(!a.finish().complete);
    }

    #[test]
    fn rejects_foreign_room_regression_authority_change_and_bad_cursor() {
        let mut a = CatchUpAcc::new("room-1", 5, None);
        assert_eq!(a.push(&page(vec![user_msg(3, "a", "x")], 3, 3, false)), Err(PageError::Malformed)); // latest < cursor
        let mut a = CatchUpAcc::new("room-1", 0, None);
        let mut foreign = user_msg(1, "a", "x");
        foreign.room_id = "other".into();
        assert_eq!(a.push(&page(vec![foreign], 1, 1, false)), Err(PageError::ForeignFact));
        let mut a = CatchUpAcc::new("room-1", 0, Some(RoomAuthorityRef { gateway_id: "g".into(), epoch: 0 }));
        assert_eq!(a.push(&page(vec![], 0, 0, false)), Err(PageError::AuthorityChanged));
        let mut a = CatchUpAcc::new("room-1", 0, None);
        assert_eq!(a.push(&page(vec![user_msg(1, "a", "x")], 7, 7, false)), Err(PageError::CursorMismatch));
        let mut a = CatchUpAcc::new("room-1", 0, None);
        assert_eq!(a.push(&page(vec![user_msg(2, "a", "x"), user_msg(2, "b", "x")], 2, 2, false)), Err(PageError::ForeignFact)); // non-increasing seq
        let mut a = CatchUpAcc::new("room-1", 0, None);
        let mut p = page(vec![], 0, 0, false);
        p.authority = None;
        assert_eq!(a.push(&p), Err(PageError::Malformed));
    }

    #[test]
    fn event_from_a_different_authority_epoch_is_foreign() {
        let mut a = CatchUpAcc::new("room-1", 0, None);
        let mut e = user_msg(1, "a", "x");
        e.authority_epoch = Some(9);
        assert_eq!(a.push(&page(vec![e], 1, 1, false)), Err(PageError::ForeignFact));
    }
}
