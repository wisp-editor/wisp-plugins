# Prettier

Install this pack and approve its local formatter. Each package needs a
`package.json` and its own `node_modules/.bin/prettier`. Wisp starts it in
that package with the real file path and sends the unsaved text over stdin.
This lets Prettier find package settings and ignore files. Wisp never
installs dependencies or falls back to another package.

Use **Format File** or select `prettier:prettier` in
[Format on Save](../../docs/plugins.md#format-on-save).
The [fixture](../../fixtures/js-ts/README.md#linting-and-formatting)
checks versions 3.8.2 and 3.9.6.
