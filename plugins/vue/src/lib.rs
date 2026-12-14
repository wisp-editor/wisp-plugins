//! The project that owns the component also owns its TypeScript plugin.
use serde_json::{Value, json};
use wisp_sdk::{Activation, Plugin, Result, language::HookContext};

struct Vue;

impl Plugin for Vue {
    fn activate(_: Activation) -> Result<Self> {
        Ok(Self)
    }

    async fn initialization_options(hook: HookContext<Option<Value>>) -> Result<Option<Value>> {
        let mut options = hook.declared.unwrap_or_default();
        options["plugins"] = json!([{
            "name": "@vue/typescript-plugin",
            "location": hook.path,
            "languages": ["vue"]
        }]);
        Ok(Some(options))
    }
}

wisp_sdk::export!(Vue);
