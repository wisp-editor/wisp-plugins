//! `export!` expands in a plugin's crate, outside the SDK, with the SDK as
//! its only dependency.

use wisp_sdk::{Activation, Plugin, Result, commands::Invocation};

struct Exported;

impl Plugin for Exported {
    fn activate(_activation: Activation) -> Result<Self> {
        Ok(Exported)
    }

    fn command(&mut self, _command: &str, _invocation: Invocation) -> Result<()> {
        Ok(())
    }
}

wisp_sdk::export!(Exported);

#[test]
fn the_export_macro_expands_outside_the_sdk() {
    // Expanding at all is the test; the exports are for the component.
    assert!(wisp_sdk::with_plugin(|_: &mut Exported| ()).is_none());
}
