# Wisp plugins

This repository contains the first-party Store plugins, their shared
libraries and the Rust SDK with its versioned WIT interfaces. Each
plugin has a `wisp-plugin.toml`. The groups in
[plugins/js-bundles/bundles.json](plugins/js-bundles/bundles.json)
describe collections of those plugins.

Use the Rust toolchain pinned at the repository root. For example, to
build the Angular component and test the SDK, run

```sh
cargo build --locked --release --target wasm32-wasip2 --manifest-path plugins/frameworks/angular/Cargo.toml
cargo test --manifest-path crates/wisp_sdk/Cargo.toml
```

The Store builds plugins from reviewed Git commits. Its `wisp-kit.json`
pins the Linux x86-64 CLI available in this repository's Releases.
Compare the downloaded executable's SHA-256 with that pin before using it.
Run `wisp-plugin help` for build, check, package and test commands.
The JS runtime and browser adapters require separate tool setup.

First-party plugin and SDK sources are distributed under [Apache-2.0](LICENSE).
