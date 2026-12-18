//! The numbers the form gives each fault code, failure code, ending, task
//! state, resource state, known item, known fact and reply.
//!
//! Each table is written here by hand, in both directions, and never taken
//! from a case's position or its text: the machine may reorder its cases or
//! rename them, and the bytes stay the same. Each direction from a case is
//! a `match` with no wildcard arm, so a case another change adds fails to
//! compile here until it is given a number (and the format version moves).
//! A number no case has reads as `UnknownTag`, naming the table.

use nux_machine::{Ending, FailureCode, FaultCode, ResourceState, TaskState};

/// A fault code's number.
pub(crate) fn fault_code(code: FaultCode) -> u8 {
    match code {
        FaultCode::PlanUnreadable => 1,
        FaultCode::PlanNeeds => 2,
        FaultCode::RecordMismatch => 3,
        FaultCode::RecordFull => 4,
        FaultCode::ActionCheck => 5,
        FaultCode::EngineFailed => 6,
        FaultCode::EngineDeadline => 7,
        FaultCode::FirstFrameDeadline => 8,
    }
}

/// The fault code with this number.
pub(crate) fn fault_code_of(number: u8) -> Option<FaultCode> {
    Some(match number {
        1 => FaultCode::PlanUnreadable,
        2 => FaultCode::PlanNeeds,
        3 => FaultCode::RecordMismatch,
        4 => FaultCode::RecordFull,
        5 => FaultCode::ActionCheck,
        6 => FaultCode::EngineFailed,
        7 => FaultCode::EngineDeadline,
        8 => FaultCode::FirstFrameDeadline,
        _ => return None,
    })
}

/// A failure code's number.
pub(crate) fn failure_code(code: FailureCode) -> u8 {
    match code {
        FailureCode::Offline => 1,
        FailureCode::Timeout => 2,
        FailureCode::Refused => 3,
        FailureCode::Shape => 4,
        FailureCode::Error => 5,
    }
}

/// The failure code with this number.
pub(crate) fn failure_code_of(number: u8) -> Option<FailureCode> {
    Some(match number {
        1 => FailureCode::Offline,
        2 => FailureCode::Timeout,
        3 => FailureCode::Refused,
        4 => FailureCode::Shape,
        5 => FailureCode::Error,
        _ => return None,
    })
}

/// The numbers of an ending's cases. What a case carries follows its
/// number (`record.rs`).
pub(crate) mod ending {
    pub(crate) const FINISHED: u8 = 1;
    pub(crate) const EXITED: u8 = 2;
    pub(crate) const FAULT: u8 = 3;
    pub(crate) const ANSWERED: u8 = 4;
    pub(crate) const FAILED: u8 = 5;
    pub(crate) const UNSTARTED: u8 = 6;
}

/// An ending's number.
pub(crate) fn ending(case: &Ending) -> u8 {
    match case {
        Ending::Finished => ending::FINISHED,
        Ending::Exited => ending::EXITED,
        Ending::Fault(_) => ending::FAULT,
        Ending::Answered(_) => ending::ANSWERED,
        Ending::Failed(_) => ending::FAILED,
        Ending::Unstarted => ending::UNSTARTED,
    }
}

/// The numbers of a task state's cases.
pub(crate) mod task_state {
    pub(crate) const IDLE: u8 = 1;
    pub(crate) const ARMED: u8 = 2;
    pub(crate) const DUE: u8 = 3;
    pub(crate) const SPENT: u8 = 4;
}

/// A task state's number.
pub(crate) fn task_state(state: TaskState) -> u8 {
    match state {
        TaskState::Idle => task_state::IDLE,
        TaskState::Armed { .. } => task_state::ARMED,
        TaskState::Due { .. } => task_state::DUE,
        TaskState::Spent => task_state::SPENT,
    }
}

/// The numbers of a resource state's cases.
pub(crate) mod resource_state {
    pub(crate) const LOADING: u8 = 1;
    pub(crate) const READY: u8 = 2;
    pub(crate) const FAILED: u8 = 3;
    pub(crate) const OPEN: u8 = 4;
}

/// The numbers of a known item's cases.
pub(crate) mod known_item {
    pub(crate) const RESOURCE: u8 = 1;
    pub(crate) const FACT: u8 = 2;
}

/// The numbers of which fact a known item gives.
pub(crate) mod known_fact {
    pub(crate) const HERE: u8 = 1;
    pub(crate) const CLEAR: u8 = 2;
    pub(crate) const FACT: u8 = 3;
}

/// The numbers of a reply's cases.
pub(crate) mod reply {
    pub(crate) const VALUE: u8 = 1;
    pub(crate) const FAILURE: u8 = 2;
}

/// A resource state's number.
pub(crate) fn resource_state(state: &ResourceState) -> u8 {
    match state {
        ResourceState::Loading => resource_state::LOADING,
        ResourceState::Ready(_) => resource_state::READY,
        ResourceState::Failed => resource_state::FAILED,
        ResourceState::Open => resource_state::OPEN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each code's number reads back as that code, no two codes share a
    /// number, and every other number reads as no code.
    #[test]
    fn the_code_tables_go_both_ways() {
        for code in FaultCode::ALL {
            assert_eq!(fault_code_of(fault_code(code)), Some(code));
        }
        for code in FailureCode::ALL {
            assert_eq!(failure_code_of(failure_code(code)), Some(code));
        }
        for number in 0..=u8::MAX {
            if let Some(code) = fault_code_of(number) {
                assert_eq!(fault_code(code), number);
            }
            if let Some(code) = failure_code_of(number) {
                assert_eq!(failure_code(code), number);
            }
        }
        assert_eq!((0..=u8::MAX).filter_map(fault_code_of).count(), FaultCode::ALL.len());
        assert_eq!((0..=u8::MAX).filter_map(failure_code_of).count(), FailureCode::ALL.len());
    }
}
