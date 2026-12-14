# ESLint

Install ESLint and a compatible `vscode-eslint-language-server` in the
project, then approve this pack in a trusted folder. Wisp starts it next
to the main server in projects with an ESLint flat configuration file.
The [server settings](settings.json) enable checks while typing and
direct fixes. Wisp requests diagnostics for the current editor revision.

Use Problems to jump to an issue. For automatic fixes enable
`source.fixAll.eslint` in
[code_actions_on_save](../../docs/plugins.md#format-on-save).
Formatter selection is independent. The package does not include a
parser for TypeScript. Configure one in your ESLint project when needed.
The [fixture](../../fixtures/js-ts/README.md#linting-and-formatting)
uses ESLint 10.17.0 and vscode-langservers-extracted 4.10.0.
