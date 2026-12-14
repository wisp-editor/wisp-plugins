# Vue

Open a Vue component in a trusted project with local
`typescript-language-server`, `typescript`, `@vue/language-server`,
`@vue/typescript-plugin` and `vue`. Use the versions in
[the fixture](../../fixtures/js-ts/apps/vue/package.json) to reproduce
the checks. See the [build and install commands](../../fixtures/js-ts/README.md).
Wisp 2.12 plugin API is required. Wisp asks to run two native programs.

The Vue file claim uses HTML highlighting. For these files only, the
`vue-typescript` server loads the workspace's Vue TypeScript plugin.
The `vue-language-server` server joins it under the nearest package,
tsconfig or jsconfig marker. It uses the
[Vue 3 relay](https://github.com/vuejs/language-tools/wiki/Neovim)
for the declared operations. Wisp requires an explicit file in the
request and both servers must have that document open at the same root.
The relay declines opaque auto-import resolution payloads. Rename stays
with TypeScript. Disable the additional server with
`language_servers.vue-language-server.enabled` to keep just TypeScript.

This setup targets tsserver. The native TypeScript 7 command in the
mixed workspace test has a separate launch path and does not participate
in this relay. For section and route navigation, builds and debugging,
install the optional [Vue Project or Nuxt plugin](../frameworks).
They have separate grants. You can keep Vue language support enabled
without allowing project commands.

## Component regions

Keep one physical URI open for the whole component. Both servers receive
that URI and the current buffer. TypeScript maps template expressions and
script symbols to the file. The Vue server supplies HTML and CSS tooling.
Wisp validates edits against the physical source, including unsaved
changes, before modifying any buffer. The packaged test exercises the
template binding, script declaration and scoped style in
`fixtures/js-ts/apps/vue/App.vue`. It never writes the source file.
