# Biome

Install `@biomejs/biome` locally and approve the pack. A project with
`biome.json` or `biome.jsonc` starts the [Biome proxy](https://biomejs.dev/reference/cli/)
for diagnostics and actions. Biome manages its daemon. Formatting uses
the same package's CLI and stdin. Select `biome:biome` in
[Format on Save](../../docs/plugins.md#format-on-save) or pick it
manually. Formatting needs the binary in the nearest package's
`node_modules/.bin`. The [fixture](../../fixtures/js-ts/README.md#linting-and-formatting)
uses Biome 2.6.11.
