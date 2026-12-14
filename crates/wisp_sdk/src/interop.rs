//! Query a declared service in this window. The future owns its request.
use crate::{
    Error, Result,
    bindings::wisp::interop::host,
    executor::{self, Route, Shared},
};

/// A provider receives the caller's minimum supported contract version.
pub struct Query {
    pub caller: String,
    pub service: String,
    pub major: u16,
    pub minor: u16,
    pub json: String,
}

/// Send at most 16 KiB of JSON and receive up to 64 KiB. Dropping the
/// future cancels delivery. Treat responses as untrusted data.
pub async fn request(service: &str, json: &str) -> Result<String> {
    crate::host::inside_wisp("interop.start");
    let id = host::start(service, json).map_err(|e| Error::host("interop.start", e))?;
    let answer = Shared::new(None::<std::result::Result<String, String>>);
    let mut guard =
        executor::register(Route::Service(id), &answer).on_drop(move || host::cancel(id));
    let outcome = answer.wait(Option::take).await;
    guard.detach();
    Ok(outcome?)
}
