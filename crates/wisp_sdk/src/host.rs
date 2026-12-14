//! What host calls do outside Wisp.

/// Whether this build runs as a wasm component, where Wisp provides the
/// host calls.
pub(crate) const INSIDE_WISP: bool = cfg!(target_family = "wasm");

/// Stops a native build at a host call, which only Wisp can answer, so a
/// plugin's pure logic takes plain `cargo test` and a stray host call says
/// what happened.
#[track_caller]
pub(crate) fn inside_wisp(call: &str) {
    if !INSIDE_WISP {
        panic!(
            "`{call}` is only available inside Wisp: host calls work when the plugin runs \
             as a wasm component, in Wisp or under `wisp-plugin test`. Test pure logic \
             natively with `cargo test`, and host calls with `wisp-plugin test`."
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[should_panic(expected = "`ui.notify` is only available inside Wisp")]
    fn host_calls_panic_natively_with_the_call_name() {
        super::inside_wisp("ui.notify");
    }
}
