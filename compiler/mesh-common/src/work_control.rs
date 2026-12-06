//! Cooperative, job-scoped work control, separate from algorithmic limits.

use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Interruption by the caller's work policy, not an algorithm's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkStopped {
    Cancelled,
    Deadline,
    Allowance,
}

impl fmt::Display for WorkStopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "editor work cancelled",
            Self::Deadline => "editor work deadline reached",
            Self::Allowance => "editor work allowance exhausted",
        })
    }
}

impl std::error::Error for WorkStopped {}

/// One control per job. Pass by reference to every cooperative stage so
/// neither its allowance nor its absolute deadline resets between stages.
/// The job owns the control; other threads may set its cancellation flag.
pub struct WorkControl<'a> {
    editor: Option<EditorWork<'a>>,
}

struct EditorWork<'a> {
    cancelled: &'a AtomicBool,
    deadline: Instant,
    remaining: Cell<usize>,
    stopped: Cell<Option<WorkStopped>>,
}

impl<'a> WorkControl<'a> {
    /// CLI policy: no additional editor limits. Intrinsic checker limits
    /// still apply at their existing owners.
    pub const fn cli() -> Self {
        Self { editor: None }
    }

    pub fn editor(cancelled: &'a AtomicBool, deadline: Instant, allowance: usize) -> Self {
        Self {
            editor: Some(EditorWork {
                cancelled,
                deadline,
                remaining: Cell::new(allowance),
                stopped: Cell::new(None),
            }),
        }
    }

    /// Unspent editor allowance; CLI has no additional allowance.
    pub fn remaining_allowance(&self) -> Option<usize> {
        self.editor.as_ref().map(|editor| editor.remaining.get())
    }

    /// Time left for a subordinate computation. The caller still owns the
    /// absolute deadline (including transport and cleanup).
    pub fn remaining_time(&self) -> Option<Duration> {
        self.editor
            .as_ref()
            .map(|editor| editor.deadline.saturating_duration_since(Instant::now()))
    }

    /// Check without spending allowance. A stop, once observed, is sticky.
    #[inline]
    pub fn checkpoint(&self) -> Result<(), WorkStopped> {
        self.charge(0)
    }

    /// Charge before doing a unit of work. Never wrap or reset the allowance,
    /// even when the requested charge exceeds the remaining amount.
    #[inline]
    pub fn charge(&self, units: usize) -> Result<(), WorkStopped> {
        let Some(editor) = &self.editor else {
            return Ok(());
        };
        if let Some(reason) = editor.stopped.get() {
            return Err(reason);
        }
        let reason = if editor.cancelled.load(Ordering::Acquire) {
            WorkStopped::Cancelled
        } else if Instant::now() >= editor.deadline {
            WorkStopped::Deadline
        } else if let Some(left) = editor.remaining.get().checked_sub(units) {
            editor.remaining.set(left);
            return Ok(());
        } else {
            WorkStopped::Allowance
        };
        editor.stopped.set(Some(reason));
        Err(reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::time::Duration;

    #[test]
    fn cli_has_no_editor_allowance_or_deadline() {
        let work = WorkControl::cli();
        assert_eq!(work.charge(usize::MAX), Ok(()));
        assert_eq!(work.charge(usize::MAX), Ok(()));
    }

    #[test]
    fn editor_allowance_is_shared_and_stop_is_sticky() {
        let cancelled = AtomicBool::new(false);
        let work = WorkControl::editor(&cancelled, Instant::now() + Duration::from_secs(60), 3);
        let stage = |work: &WorkControl<'_>| work.charge(2);
        assert_eq!(stage(&work), Ok(()));
        assert_eq!(work.charge(1), Ok(()));
        assert_eq!(work.checkpoint(), Ok(()));
        assert_eq!(stage(&work), Err(WorkStopped::Allowance));
        assert_eq!(work.checkpoint(), Err(WorkStopped::Allowance));
    }

    #[test]
    fn expired_absolute_deadline_is_distinct() {
        let cancelled = AtomicBool::new(false);
        let work = WorkControl::editor(&cancelled, Instant::now(), 10);
        assert_eq!(work.checkpoint(), Err(WorkStopped::Deadline));
    }

    #[test]
    fn cancellation_between_work_units_needs_no_sleep() {
        let cancelled = AtomicBool::new(false);
        let entered = Barrier::new(2);
        let resume = Barrier::new(2);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let work =
                    WorkControl::editor(&cancelled, Instant::now() + Duration::from_secs(60), 10);
                assert_eq!(work.charge(1), Ok(()));
                entered.wait();
                resume.wait();
                work.charge(1)
            });
            entered.wait();
            cancelled.store(true, Ordering::Release);
            resume.wait();
            assert_eq!(worker.join().unwrap(), Err(WorkStopped::Cancelled));
        });
    }
}
