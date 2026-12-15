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

## Appearance packs

Palenight, One Dark Pro, Dracula and Night Owl add 15 themes. Install any
of the four packs and select a variant in the theme picker. Rainbow Brackets
colors pairs by nesting depth and requires Wisp plugin API 2.14.0 or later.

First-party plugin and SDK sources use [Apache-2.0](LICENSE) unless a plugin
specifies another license. The four theme packs include their upstream MIT
licenses in their respective directories.
