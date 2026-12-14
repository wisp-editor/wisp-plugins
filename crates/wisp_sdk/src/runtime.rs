//! The plugin's own runtime (`wisp:runtime`): its log, timers and facts
//! about where it runs. Needs no capability.
//!
//! ```no_run
//! use std::time::Duration;
//! use wisp_sdk::runtime;
//!
//! wisp_sdk::spawn(async {
//!     runtime::sleep(Duration::from_millis(300)).await;
//!     wisp_sdk::info!("300 ms later, in {}", runtime::about().wisp_version);
//!     Ok(())
//! });
//! ```

use std::{
    fmt,
    future::Future,
    path::PathBuf,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use crate::{
    bindings::wisp::runtime::host,
    executor::{self, Guard, Route, Shared},
    host::{INSIDE_WISP, inside_wisp},
};

pub use host::{About, Level, Os, TimerId};

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::Trace => "trace",
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
        })
    }
}

/// Adds a line to the plugin's log, which Show Log in Wisp and a failed
/// `wisp-plugin test` scenario show. The log keeps the newest 2,000 lines.
/// `println!` lands there too, as `info`, and `eprintln!` as `warn`.
///
/// The macros [`info!`](macro@crate::info), [`warn!`](macro@crate::warn),
/// [`error!`](macro@crate::error), [`debug!`](macro@crate::debug) and
/// [`trace!`](macro@crate::trace) format and log in one step.
///
/// Unlike other host calls, a native build prints the line to stderr
/// instead of panicking, so logging code takes `cargo test`.
///
/// ```no_run
/// use wisp_sdk::runtime::{Level, log};
///
/// log(Level::Warn, "jest.config.js not found, using defaults");
/// ```
pub fn log(level: Level, message: impl AsRef<str>) {
    let message = message.as_ref();
    if INSIDE_WISP {
        host::log(level, message);
    } else {
        eprintln!("[{level}] {message}");
        #[cfg(test)]
        LOGGED.with_borrow_mut(|lines| lines.push(format!("[{level}] {message}")));
    }
}

#[cfg(test)]
thread_local! {
    /// Lines logged natively on this thread, for the SDK's own tests.
    static LOGGED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Takes the lines logged natively on this thread so far.
#[cfg(test)]
pub(crate) fn take_logged() -> Vec<String> {
    LOGGED.take()
}

/// Logs a formatted line at `info`, as [`runtime::log`](crate::runtime::log)
/// does.
///
/// ```no_run
/// wisp_sdk::info!("found {} test files", 12);
/// ```
#[macro_export]
macro_rules! info {
    ($($arg:tt)+) => {
        $crate::runtime::log($crate::runtime::Level::Info, ::std::format!($($arg)+))
    };
}

/// Logs a formatted line at `warn`, as [`runtime::log`](crate::runtime::log)
/// does.
///
/// ```no_run
/// wisp_sdk::warn!("no jest.config.js in {}", "/p");
/// ```
#[macro_export]
macro_rules! warn {
    ($($arg:tt)+) => {
        $crate::runtime::log($crate::runtime::Level::Warn, ::std::format!($($arg)+))
    };
}

/// Logs a formatted line at `error`, as [`runtime::log`](crate::runtime::log)
/// does.
///
/// ```no_run
/// wisp_sdk::error!("jest exited with {}", 1);
/// ```
#[macro_export]
macro_rules! error {
    ($($arg:tt)+) => {
        $crate::runtime::log($crate::runtime::Level::Error, ::std::format!($($arg)+))
    };
}

/// Logs a formatted line at `debug`, as [`runtime::log`](crate::runtime::log)
/// does.
///
/// ```no_run
/// wisp_sdk::debug!("spawned process {}", 3);
/// ```
#[macro_export]
macro_rules! debug {
    ($($arg:tt)+) => {
        $crate::runtime::log($crate::runtime::Level::Debug, ::std::format!($($arg)+))
    };
}

/// Logs a formatted line at `trace`, as [`runtime::log`](crate::runtime::log)
/// does.
///
/// ```no_run
/// wisp_sdk::trace!("chunk of {} bytes", 512);
/// ```
#[macro_export]
macro_rules! trace {
    ($($arg:tt)+) => {
        $crate::runtime::log($crate::runtime::Level::Trace, ::std::format!($($arg)+))
    };
}

/// Facts about the plugin and where it runs, fixed for the instance: its
/// id and version, Wisp's version, the project folder and the OS.
///
/// ```no_run
/// let about = wisp_sdk::runtime::about();
/// wisp_sdk::info!("{} {} on Wisp {}", about.plugin_id, about.plugin_version, about.wisp_version);
/// ```
pub fn about() -> About {
    inside_wisp("runtime.info");
    host::info()
}

/// The absolute path of the folder the window has open, or `None` for a
/// window without one. With the `workspace` capability, `std::fs` and
/// [`wisp_sdk::fs`](crate::fs) read files under it at this same path.
pub fn project_root() -> Option<PathBuf> {
    about().project_root.map(PathBuf::from)
}

/// Milliseconds for a timer, saturating at about 49 days.
fn millis(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

/// Sets a raw timer whose fires go to
/// [`Plugin::timer_fired`](crate::Plugin::timer_fired), after `delay` and,
/// with `repeat`, every `delay` after that (at most every 10 ms). Most
/// plugins want [`sleep`] or [`every`], which are futures and cancel
/// themselves when dropped. Timers end with the instance.
pub fn set_timer(delay: Duration, repeat: bool) -> TimerId {
    inside_wisp("runtime.set-timer");
    host::set_timer(millis(delay), repeat)
}

/// Cancels a timer from [`set_timer`]. Once this returns its fire never
/// arrives, even if it was due. Cancelling a timer that ended does nothing.
pub fn cancel_timer(timer: TimerId) {
    inside_wisp("runtime.cancel-timer");
    host::cancel_timer(timer);
}

/// A timer's route, counting fires not yet taken, cancelled on the host
/// when the handle drops.
fn timer_route(timer: TimerId) -> (Shared<u64>, Guard) {
    let fires = Shared::new(0u64);
    let guard = executor::register(Route::Timer(timer), &fires).on_drop(move || {
        if INSIDE_WISP {
            host::cancel_timer(timer);
        }
    });
    (fires, guard)
}

/// Waits for `duration`, without holding Wisp: the task sleeps and other
/// events run meanwhile.
///
/// ```no_run
/// use std::time::Duration;
///
/// wisp_sdk::spawn(async {
///     wisp_sdk::runtime::sleep(Duration::from_secs(1)).await;
///     wisp_sdk::info!("a second later");
///     Ok(())
/// });
/// ```
pub fn sleep(duration: Duration) -> Sleep {
    Sleep::attached(set_timer(duration, false))
}

/// The future [`sleep`] returns. Dropping it cancels the timer.
#[must_use = "a Sleep does nothing unless awaited"]
pub struct Sleep {
    fires: Shared<u64>,
    _guard: Guard,
}

impl Sleep {
    pub(crate) fn attached(timer: TimerId) -> Self {
        let (fires, guard) = timer_route(timer);
        Self {
            fires,
            _guard: guard,
        }
    }
}

impl Future for Sleep {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        self.fires
            .poll(cx, |fires| (*fires > 0).then(|| *fires = 0))
    }
}

/// Ticks every `period`, the first time one `period` from now, for work
/// such as polling a file. A tick that falls behind arrives once, not once
/// per missed period. Dropping the [`Interval`] cancels it.
///
/// ```no_run
/// use std::time::Duration;
///
/// wisp_sdk::spawn(async {
///     let mut every = wisp_sdk::runtime::every(Duration::from_secs(5));
///     loop {
///         every.tick().await;
///         wisp_sdk::debug!("five more seconds");
///     }
/// });
/// ```
pub fn every(period: Duration) -> Interval {
    Interval::attached(set_timer(period, true))
}

/// A repeating timer from [`every`].
pub struct Interval {
    timer: TimerId,
    fires: Shared<u64>,
    _guard: Guard,
}

impl Interval {
    pub(crate) fn attached(timer: TimerId) -> Self {
        let (fires, guard) = timer_route(timer);
        Self {
            timer,
            fires,
            _guard: guard,
        }
    }

    /// The timer's id.
    pub fn id(&self) -> TimerId {
        self.timer
    }

    /// Waits for the next tick. Ticks that arrived since the last call
    /// count as one.
    pub async fn tick(&mut self) {
        self.fires
            .wait(|fires| (*fires > 0).then(|| *fires = 0))
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::*;
    use crate::executor::{deliver, run_until_stalled, spawn};

    #[test]
    fn a_sleep_ends_when_its_timer_fires() {
        let done = Rc::new(Cell::new(false));
        let flag = done.clone();
        spawn(async move {
            Sleep::attached(4).await;
            flag.set(true);
            Ok(())
        });
        run_until_stalled();
        assert!(!done.get());
        assert!(!deliver::<u64>(Route::Timer(5), |n| *n += 1));
        assert!(deliver::<u64>(Route::Timer(4), |n| *n += 1));
        run_until_stalled();
        assert!(done.get());
        // The finished sleep let go of its route.
        assert!(!deliver::<u64>(Route::Timer(4), |n| *n += 1));
    }

    #[test]
    fn ticks_that_pile_up_count_once() {
        let ticks = Rc::new(Cell::new(0));
        let count = ticks.clone();
        spawn(async move {
            let mut interval = Interval::attached(9);
            loop {
                interval.tick().await;
                count.set(count.get() + 1);
            }
        });
        run_until_stalled();
        deliver::<u64>(Route::Timer(9), |n| *n += 1);
        deliver::<u64>(Route::Timer(9), |n| *n += 1);
        run_until_stalled();
        assert_eq!(ticks.get(), 1);
        deliver::<u64>(Route::Timer(9), |n| *n += 1);
        run_until_stalled();
        assert_eq!(ticks.get(), 2);
    }

    #[test]
    fn durations_become_saturating_milliseconds() {
        assert_eq!(millis(Duration::from_millis(250)), 250);
        assert_eq!(millis(Duration::from_secs(u64::MAX)), u32::MAX);
    }
}
