# Svelte Language Server

Install this pack for Svelte and SvelteKit. Approve `svelteserver` for
trusted projects. Install `svelte-language-server`, Svelte and TypeScript
in the owning package. For component formatting install Prettier and
`prettier-plugin-svelte` there too. See the
[fixture](../../fixtures/js-ts/apps/svelte/.prettierrc).

Wisp already highlights .svelte files. The server provides component
completion, pull diagnostics, navigation, rename and formatting over the
physical file. Build SvelteKit once to generate its page types. Use
the optional [project plugins](../frameworks) for navigation, scripts
and browser debugging. Only the language pack is needed for editing.
