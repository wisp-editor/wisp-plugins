//! The plugin's single-threaded executor, and the routes that turn host
//! events into wakeups.
//!
//! Wisp calls the plugin's exports one at a time. Each call ends by polling
//! every task that's ready until none is, so spawned work runs between
//! events and never while Wisp waits on a call for long. A host call that
//! takes time returns an id; the handle the SDK makes for it (a process, a
//! timer, a quick pick) registers a route for that id, and the event that
//! carries the id updates the handle's shared state and wakes its tasks.
//! An event whose id no handle holds goes to the plugin's handler instead.

use std::{
    any::Any,
    cell::RefCell,
    collections::{HashMap, VecDeque},
    future::Future,
    pin::Pin,
    rc::Rc,
    sync::{Arc, Mutex},
    task::{Context, Poll, Wake, Waker},
};

use crate::Error;

type Task = Pin<Box<dyn Future<Output = ()>>>;

/// Task ids woken and not yet polled. A waker must be `Send`, so the queue
/// is behind a mutex even though one thread uses it.
#[derive(Default)]
struct Ready(Mutex<VecDeque<usize>>);

impl Ready {
    fn push(&self, id: usize) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(id);
    }

    fn pop(&self) -> Option<usize> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
    }
}

struct TaskWaker {
    id: usize,
    ready: Arc<Ready>,
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.ready.push(self.id);
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.ready.push(self.id);
    }
}

#[derive(Default)]
struct Executor {
    /// Tasks by id. A task being polled is taken out of its slot.
    tasks: Vec<Option<Task>>,
    /// Slots of finished tasks, to reuse.
    free: Vec<usize>,
    ready: Arc<Ready>,
}

thread_local! {
    static EXECUTOR: RefCell<Executor> = RefCell::default();
    static ROUTES: RefCell<HashMap<Route, Rc<dyn Any>>> = RefCell::default();
}

/// Runs `future` on the plugin's executor, so a handler can wait on
/// processes, timers and the user without holding Wisp.
///
/// The task starts when the current handler returns, and runs whenever an
/// event it waits on arrives. It returns a [`Result`](crate::Result), so
/// `?` works inside; an error is logged. End it with `Ok(())`; a task that
/// loops forever needs nothing. There is one thread: tasks take turns at
/// each `.await`, and a task that computes for long holds every other one,
/// and the call Wisp made.
///
/// ```no_run
/// use wisp_sdk::{process::{Command, Process}, ui};
///
/// wisp_sdk::spawn(async {
///     let status = Process::spawn(Command::new("jest").arg("--version"))?
///         .wait()
///         .await;
///     ui::info(format!("jest exited with {status}"));
///     Ok(())
/// });
/// ```
pub fn spawn<F>(future: F)
where
    F: Future<Output = Result<(), Error>> + 'static,
{
    let task: Task = Box::pin(async move {
        if let Err(error) = future.await {
            crate::runtime::log(
                crate::runtime::Level::Error,
                format!("a spawned task failed: {error}"),
            );
        }
    });
    EXECUTOR.with_borrow_mut(|executor| {
        let id = match executor.free.pop() {
            Some(id) => {
                executor.tasks[id] = Some(task);
                id
            }
            None => {
                executor.tasks.push(Some(task));
                executor.tasks.len() - 1
            }
        };
        executor.ready.push(id);
    });
}

/// Polls ready tasks until none is ready. Every export ends with this.
pub(crate) fn run_until_stalled() {
    let ready = EXECUTOR.with_borrow(|executor| executor.ready.clone());
    while let Some(id) = ready.pop() {
        let task = EXECUTOR.with_borrow_mut(|executor| executor.tasks.get_mut(id)?.take());
        // A stale wakeup for a task that finished, or a second wakeup for
        // one polled since.
        let Some(mut task) = task else { continue };
        let waker = Waker::from(Arc::new(TaskWaker {
            id,
            ready: ready.clone(),
        }));
        let done = task
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_ready();
        EXECUTOR.with_borrow_mut(|executor| {
            if done {
                executor.free.push(id);
            } else {
                executor.tasks[id] = Some(task);
            }
        });
    }
}

/// Drops every task, as the plugin stops.
pub(crate) fn clear() {
    let tasks = EXECUTOR.with_borrow_mut(std::mem::take);
    drop(tasks);
}

/// How many tasks haven't finished.
#[cfg(test)]
pub(crate) fn pending() -> usize {
    EXECUTOR.with_borrow(|executor| executor.tasks.iter().flatten().count())
}

/// State a handle shares with the route that feeds it, and the wakers of
/// the tasks waiting on it.
pub(crate) struct Shared<S>(Rc<RefCell<SharedState<S>>>);

pub(crate) struct SharedState<S> {
    state: S,
    wakers: Vec<Waker>,
}

impl<S> Clone for Shared<S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<S: 'static> Shared<S> {
    pub(crate) fn new(state: S) -> Self {
        Self(Rc::new(RefCell::new(SharedState {
            state,
            wakers: Vec::new(),
        })))
    }

    /// Changes the state and wakes every task waiting on it.
    pub(crate) fn update<R>(&self, change: impl FnOnce(&mut S) -> R) -> R {
        let (result, wakers) = {
            let mut shared = self.0.borrow_mut();
            let result = change(&mut shared.state);
            (result, std::mem::take(&mut shared.wakers))
        };
        for waker in wakers {
            waker.wake();
        }
        result
    }

    /// Reads or changes the state without waking anyone.
    pub(crate) fn with<R>(&self, read: impl FnOnce(&mut S) -> R) -> R {
        read(&mut self.0.borrow_mut().state)
    }

    /// Ready with what `take` finds, or pending until the next update.
    pub(crate) fn poll<R>(
        &self,
        cx: &mut Context<'_>,
        take: impl FnOnce(&mut S) -> Option<R>,
    ) -> Poll<R> {
        let mut shared = self.0.borrow_mut();
        match take(&mut shared.state) {
            Some(result) => Poll::Ready(result),
            None => {
                if !shared.wakers.iter().any(|w| w.will_wake(cx.waker())) {
                    shared.wakers.push(cx.waker().clone());
                }
                Poll::Pending
            }
        }
    }

    /// Waits until `take` finds something.
    pub(crate) async fn wait<R>(&self, mut take: impl FnMut(&mut S) -> Option<R>) -> R {
        std::future::poll_fn(|cx| self.poll(cx, &mut take)).await
    }
}

/// An id a host call returned, whose events a handle takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Route {
    Timer(u64),
    Service(u64),
    Network(u64),
    Discovery(u64),
    Process(u64),
    Session(u64),
    Notice(u64),
    Pick(u64),
    Input(u64),
    Watch(u64),
    Confirm(u64),
    Terminal(u64),
}

/// Sends `route`'s events to `shared` until the returned guard drops.
pub(crate) fn register<S: 'static>(route: Route, shared: &Shared<S>) -> Guard {
    let state: Rc<dyn Any> = shared.0.clone();
    ROUTES.with_borrow_mut(|routes| routes.insert(route, state));
    Guard {
        route,
        on_drop: None,
    }
}

/// Closes `route` before its guards drop, so its events go to the plugin's
/// handlers.
pub(crate) fn unregister(route: Route) {
    ROUTES.with_borrow_mut(|routes| routes.remove(&route));
}

/// Whether a handle holds `route`.
pub(crate) fn is_routed(route: Route) -> bool {
    ROUTES.with_borrow(|routes| routes.contains_key(&route))
}

/// Hands an event to the handle holding `route`, if one does: true when
/// it took it.
pub(crate) fn deliver<S: 'static>(route: Route, change: impl FnOnce(&mut S)) -> bool {
    let Some(state) = ROUTES.with_borrow(|routes| routes.get(&route).cloned()) else {
        return false;
    };
    match state.downcast::<RefCell<SharedState<S>>>() {
        Ok(state) => {
            Shared(state).update(change);
            true
        }
        Err(_) => false,
    }
}

/// Keeps a route open while a handle lives. Handles that share a route,
/// such as a process and its output, share the guard through an `Rc`.
pub(crate) struct Guard {
    route: Route,
    on_drop: Option<Box<dyn FnOnce()>>,
}

impl Guard {
    /// Runs `action` when the guard drops, such as cancelling a timer.
    /// [`Guard::detach`] skips it.
    pub(crate) fn on_drop(mut self, action: impl FnOnce() + 'static) -> Self {
        self.on_drop = Some(Box::new(action));
        self
    }

    /// Closes the route now and forgets the drop action, so the id's events
    /// go to the plugin's handlers.
    pub(crate) fn detach(&mut self) {
        self.on_drop = None;
        unregister(self.route);
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let route = self.route;
        // The thread-local is gone while the thread exits.
        let _ = ROUTES.try_with(|routes| {
            if let Ok(mut routes) = routes.try_borrow_mut() {
                routes.remove(&route);
            }
        });
        if let Some(action) = self.on_drop.take() {
            action();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn spawned_tasks_start_when_the_executor_runs() {
        let ran = Rc::new(Cell::new(false));
        let flag = ran.clone();
        spawn(async move {
            flag.set(true);
            Ok(())
        });
        assert!(!ran.get());
        run_until_stalled();
        assert!(ran.get());
        assert_eq!(pending(), 0);
    }

    #[test]
    fn a_delivered_event_wakes_the_task_waiting_on_its_route() {
        let shared = Shared::new(Vec::<u32>::new());
        let _guard = register(Route::Timer(7), &shared);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (state, out) = (shared.clone(), seen.clone());
        spawn(async move {
            for _ in 0..2 {
                let value = state.wait(|values| values.pop()).await;
                out.borrow_mut().push(value);
            }
            Ok(())
        });
        run_until_stalled();
        assert_eq!(pending(), 1);
        assert!(deliver::<Vec<u32>>(Route::Timer(7), |v| v.push(1)));
        run_until_stalled();
        assert!(deliver::<Vec<u32>>(Route::Timer(7), |v| v.push(2)));
        run_until_stalled();
        assert_eq!(*seen.borrow(), [1, 2]);
        assert_eq!(pending(), 0);
    }

    #[test]
    fn events_for_ids_nobody_holds_are_not_taken() {
        assert!(!deliver::<u32>(Route::Process(1), |_| {}));
        let shared = Shared::new(0u32);
        let guard = register(Route::Process(1), &shared);
        // Another kind's id with the same number is another route.
        assert!(!deliver::<u32>(Route::Session(1), |_| {}));
        assert!(deliver::<u32>(Route::Process(1), |n| *n += 1));
        drop(guard);
        assert!(!deliver::<u32>(Route::Process(1), |n| *n += 1));
        assert_eq!(shared.with(|n| *n), 1);
    }

    #[test]
    fn a_guard_runs_its_drop_action_unless_detached() {
        let dropped = Rc::new(Cell::new(0));
        let count = dropped.clone();
        let guard =
            register(Route::Timer(1), &Shared::new(())).on_drop(move || count.set(count.get() + 1));
        drop(guard);
        assert_eq!(dropped.get(), 1);
        let count = dropped.clone();
        let mut guard =
            register(Route::Timer(2), &Shared::new(())).on_drop(move || count.set(count.get() + 1));
        guard.detach();
        assert!(!deliver::<()>(Route::Timer(2), |_| {}));
        drop(guard);
        assert_eq!(dropped.get(), 1);
    }

    #[test]
    fn tasks_spawned_by_tasks_run_in_the_same_pass() {
        let order = Rc::new(RefCell::new(Vec::new()));
        let outer = order.clone();
        spawn(async move {
            outer.borrow_mut().push("outer");
            let inner = outer.clone();
            spawn(async move {
                inner.borrow_mut().push("inner");
                Ok(())
            });
            Ok(())
        });
        run_until_stalled();
        assert_eq!(*order.borrow(), ["outer", "inner"]);
    }

    #[test]
    fn a_failed_task_returns_its_slot() {
        spawn(async { Err::<(), _>(Error::msg("boom")) });
        run_until_stalled();
        assert_eq!(pending(), 0);
        spawn(async { Ok(()) });
        assert_eq!(EXECUTOR.with_borrow(|e| e.tasks.len()), 1);
        run_until_stalled();
    }

    #[test]
    fn tasks_take_question_marks_and_endless_loops() {
        fn fails() -> crate::Result<u32> {
            Err(Error::msg("nope"))
        }
        spawn(async {
            let _ = fails()?;
            Ok(())
        });
        run_until_stalled();
        assert_eq!(pending(), 0);
        spawn(async {
            loop {
                std::future::pending::<()>().await;
            }
        });
        run_until_stalled();
        assert_eq!(pending(), 1);
    }
}
