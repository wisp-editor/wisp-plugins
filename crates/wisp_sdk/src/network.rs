//! Cancellable HTTP and OAuth device sign-in. Only exact HTTPS origins
//! listed in `network` are accepted. The OS stores tokens for the host.
use crate::{
    Error, Result,
    bindings::wisp::network::host,
    executor::{self, Route, Shared},
};
pub use host::{Account, Operation, Post, Signed};

/// A completed request. HTTP errors still have a status and body.
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Start while a command or click is being handled for interactive sign-in.
/// Move the returned future into `spawn`. Dropping it cancels pending work.
pub fn start(operation: Operation) -> Result<impl Future<Output = Result<Response>>> {
    crate::host::inside_wisp("network.start");
    let id = host::start(&operation).map_err(|e| Error::host("network.start", e))?;
    let answer = Shared::new(None::<std::result::Result<(u16, Vec<u8>), String>>);
    let mut guard =
        executor::register(Route::Network(id), &answer).on_drop(move || host::cancel(id));
    Ok(async move {
        let outcome = answer.wait(Option::take).await;
        guard.detach();
        let (status, body) = outcome?;
        Ok(Response { status, body })
    })
}
