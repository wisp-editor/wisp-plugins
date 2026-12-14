//! Read an approved application-wide feed from a trusted window.
//! Keep the handle while interested. A restart needs a fresh subscription.
use crate::{Error, Result, bindings::wisp::shared::host};
pub use host::Reading;

/// A window-local lease. Its ID has no meaning outside this instance.
#[must_use = "dropping a subscription releases this window's interest"]
pub struct Subscription(u64);

/// Subscribe to a declared feed such as `ssh-uptime:ops@example.org`.
/// The connection starts in the background. Poll `latest` from a timer.
pub fn subscribe(service: &str) -> Result<Subscription> {
    crate::host::inside_wisp("shared.subscribe");
    host::subscribe(service)
        .map(Subscription)
        .map_err(|e| Error::host("shared.subscribe", e))
}
impl Subscription {
    /// Only the latest reading is retained. Treat server text as untrusted.
    pub fn latest(&self) -> Result<Reading> {
        host::latest(self.0).map_err(|e| Error::host("shared.latest", e))
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        host::release(self.0);
    }
}
