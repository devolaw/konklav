//! One derived name for "what is going on in this room", in the same order as `readview::status_line`.
//! Pure: the redesigned UI draws only what is valid in each phase, and the room list shows the same word.
use crate::observer_view::{Disarm, ObserverView};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// A read-only copy of a Desktop group.
    Mirror,
    /// The room's transcript is being read.
    Loading,
    /// The room could not be read.
    Failed,
    /// The Hermes engine is down / restarting.
    Offline,
    /// Hermes is waiting for the owner's decision on a stalled turn.
    Holding,
    /// A member keeps failing and the automatic rounds are held.
    Trouble,
    /// Open questions wait for the owner.
    Needs,
    /// A linked card nobody moves.
    Stuck,
    /// The round allowance is used up.
    RoundsFull,
    Fulfilled,
    Stopped,
    Paused,
    Off,
    Working,
    Quiet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneKind {
    Ready,
    Loading,
    Failed,
}

/// Everything `phase` needs, so it can be computed for a room that is not open (from its `Status`) as well as for the open one.
#[derive(Clone, Debug)]
pub struct PhaseIn {
    pub mirror: bool,
    pub pane: PaneKind,
    pub offline: bool,
    pub pending_turns: bool,
    pub armed: bool,
    pub trouble_held: bool,
    pub asks: usize,
    pub stuck: bool,
    pub cap_hit: bool,
    pub has_record: bool,
    pub disarm: Disarm,
    pub cards_running: usize,
}

impl PhaseIn {
    pub fn hosted(o: &ObserverView, asks: usize, pane: PaneKind, offline: bool) -> Self {
        PhaseIn {
            mirror: false,
            pane,
            offline,
            pending_turns: !o.native_pending.is_empty(),
            armed: o.armed,
            trouble_held: o.trouble_held,
            asks,
            stuck: !o.stuck_work.is_empty(),
            cap_hit: o.armed
                && (o.limit_hit || o.rounds_cap.is_some_and(|c| o.rounds_used as u32 >= c)),
            has_record: o.has_record,
            disarm: o.disarm,
            cards_running: o.cards_running,
        }
    }

    pub fn mirror() -> Self {
        PhaseIn {
            mirror: true,
            pane: PaneKind::Ready,
            offline: false,
            pending_turns: false,
            armed: false,
            trouble_held: false,
            asks: 0,
            stuck: false,
            cap_hit: false,
            has_record: false,
            disarm: Disarm::None,
            cards_running: 0,
        }
    }
}

pub fn phase(i: &PhaseIn) -> Phase {
    if i.mirror {
        return Phase::Mirror;
    }
    match i.pane {
        PaneKind::Loading => return Phase::Loading,
        PaneKind::Failed => return Phase::Failed,
        PaneKind::Ready => {}
    }
    if i.offline {
        return Phase::Offline;
    }
    if i.pending_turns {
        return Phase::Holding;
    }
    if i.armed && i.trouble_held {
        return Phase::Trouble;
    }
    if i.asks > 0 {
        return Phase::Needs;
    }
    if i.stuck {
        return Phase::Stuck;
    }
    if i.cap_hit {
        return Phase::RoundsFull;
    }
    if !i.armed {
        return match i.disarm {
            Disarm::ChairDone => Phase::Fulfilled,
            Disarm::Stop => Phase::Stopped,
            _ if i.has_record => Phase::Paused,
            _ => Phase::Off,
        };
    }
    if i.cards_running > 0 {
        Phase::Working
    } else {
        Phase::Quiet
    }
}

/// The one line under a room's name in the room list.
pub fn blurb(p: Phase, asks: usize) -> String {
    match p {
        Phase::Mirror => "View only".into(),
        Phase::Loading => "Loading".into(),
        Phase::Failed => "Can't open".into(),
        Phase::Offline => "Offline".into(),
        Phase::Holding => "Your call".into(),
        Phase::Trouble => "Problem".into(),
        Phase::Needs => {
            let _ = asks;
            "Needs you".into()
        }
        Phase::Stuck => "Stuck".into(),
        Phase::RoundsFull => "Limit reached".into(),
        Phase::Fulfilled => "Done".into(),
        Phase::Stopped => "Stopped".into(),
        Phase::Paused => "Paused".into(),
        Phase::Off => "Off".into(),
        Phase::Working => "Working".into(),
        Phase::Quiet => "Quiet".into(),
    }
}

/// The button the room header carries in calm phases: (element id, label). None while a block owns the action.
pub fn primary(p: Phase, has_record: bool) -> Option<(&'static str, &'static str)> {
    match p {
        Phase::Mirror => Some(("import-room", "Make a copy")),
        Phase::Paused => Some(("arm", "Continue")),
        Phase::Fulfilled | Phase::Stopped | Phase::Off => {
            Some(("arm", if has_record { "Start again" } else { "Start" }))
        }
        Phase::Working | Phase::Quiet => Some(("pause", "Pause")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> PhaseIn {
        PhaseIn {
            mirror: false,
            pane: PaneKind::Ready,
            offline: false,
            pending_turns: false,
            armed: true,
            trouble_held: false,
            asks: 0,
            stuck: false,
            cap_hit: false,
            has_record: true,
            disarm: Disarm::None,
            cards_running: 0,
        }
    }

    #[test]
    fn calm_phases_follow_armed_and_running_cards() {
        assert_eq!(phase(&base()), Phase::Quiet);
        assert_eq!(
            phase(&PhaseIn {
                cards_running: 2,
                ..base()
            }),
            Phase::Working
        );
        assert_eq!(
            phase(&PhaseIn {
                armed: false,
                has_record: false,
                ..base()
            }),
            Phase::Off
        );
        assert_eq!(
            phase(&PhaseIn {
                armed: false,
                disarm: Disarm::User,
                ..base()
            }),
            Phase::Paused
        );
        assert_eq!(
            phase(&PhaseIn {
                armed: false,
                disarm: Disarm::Stop,
                ..base()
            }),
            Phase::Stopped
        );
        assert_eq!(
            phase(&PhaseIn {
                armed: false,
                disarm: Disarm::ChairDone,
                ..base()
            }),
            Phase::Fulfilled
        );
    }

    #[test]
    fn the_order_is_the_apps_status_line_order() {
        let all = PhaseIn {
            pending_turns: true,
            trouble_held: true,
            asks: 2,
            stuck: true,
            cap_hit: true,
            ..base()
        };
        assert_eq!(
            phase(&all),
            Phase::Holding,
            "Hermes waiting on you outranks everything"
        );
        assert_eq!(
            phase(&PhaseIn {
                pending_turns: false,
                ..all.clone()
            }),
            Phase::Trouble
        );
        assert_eq!(
            phase(&PhaseIn {
                pending_turns: false,
                trouble_held: false,
                ..all.clone()
            }),
            Phase::Needs
        );
        assert_eq!(
            phase(&PhaseIn {
                pending_turns: false,
                trouble_held: false,
                asks: 0,
                ..all.clone()
            }),
            Phase::Stuck
        );
        assert_eq!(
            phase(&PhaseIn {
                pending_turns: false,
                trouble_held: false,
                asks: 0,
                stuck: false,
                ..all
            }),
            Phase::RoundsFull
        );
    }

    #[test]
    fn failing_members_only_hold_an_armed_room() {
        assert_eq!(
            phase(&PhaseIn {
                armed: false,
                disarm: Disarm::User,
                trouble_held: true,
                ..base()
            }),
            Phase::Paused
        );
    }

    #[test]
    fn mirror_pane_and_engine_come_first() {
        assert_eq!(phase(&PhaseIn::mirror()), Phase::Mirror);
        assert_eq!(
            phase(&PhaseIn {
                pane: PaneKind::Loading,
                asks: 3,
                ..base()
            }),
            Phase::Loading
        );
        assert_eq!(
            phase(&PhaseIn {
                pane: PaneKind::Failed,
                ..base()
            }),
            Phase::Failed
        );
        assert_eq!(
            phase(&PhaseIn {
                offline: true,
                asks: 3,
                ..base()
            }),
            Phase::Offline
        );
    }

    #[test]
    fn the_header_button_exists_only_in_calm_phases() {
        for p in [
            Phase::Holding,
            Phase::Trouble,
            Phase::Needs,
            Phase::Stuck,
            Phase::RoundsFull,
        ] {
            assert!(primary(p, true).is_none(), "{p:?}");
        }
        for p in [Phase::Loading, Phase::Failed, Phase::Offline] {
            assert!(primary(p, true).is_none(), "{p:?}");
        }
        assert_eq!(primary(Phase::Off, false), Some(("arm", "Start")));
        assert_eq!(primary(Phase::Off, true), Some(("arm", "Start again")));
        assert_eq!(primary(Phase::Stopped, true), Some(("arm", "Start again")));
        assert_eq!(primary(Phase::Paused, true), Some(("arm", "Continue")));
        assert_eq!(primary(Phase::Working, true), Some(("pause", "Pause")));
        assert_eq!(
            primary(Phase::Mirror, false),
            Some(("import-room", "Make a copy"))
        );
    }

    #[test]
    fn room_list_wording() {
        assert_eq!(blurb(Phase::Needs, 3), "Needs you");
        assert_eq!(blurb(Phase::Trouble, 0), "Problem");
        assert_eq!(blurb(Phase::Holding, 0), "Your call");
        assert_eq!(blurb(Phase::Mirror, 0), "View only");
        assert_eq!(blurb(Phase::Fulfilled, 0), "Done");
        assert_eq!(blurb(Phase::Off, 0), "Off");
    }
}
