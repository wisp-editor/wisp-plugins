# Framework commands

Each directory with a manifest builds an independent Wasm plugin.
Install the frameworks you use, plus [JavaScript Projects](../js-project)
for package ownership. For debugging also install [JavaScript Browsers](../js-browser)
and its adapters. Language tools and formatters remain independently
selectable. Each plugin activates on command and checks the active file's
package dependencies. No commands execute just because you open a project.

| Pack | Direct dependency | Navigation |
| --- | --- | --- |
| Angular | `@angular/core` without Analog | Route definitions, component sources, templates and styles |
| AnalogJS | `@analogjs/platform` or `@analogjs/router` | [File routes](https://analogjs.org/docs/features/routing/overview), server entries and templates |
| React | `react` without Next.js, React Router framework mode or TanStack Start | JSX and TSX components and sources |
| Next.js | `next` | App Router pages, [route handlers](https://nextjs.org/docs/app/api-reference/file-conventions/route), layouts and Pages Router files |
| React Router | `react-router`, `react-router-dom` or `@react-router/dev` | [Route configuration](https://reactrouter.com/start/framework/routing), modules under app/routes or src/routes and components |
| TanStack Start | `@tanstack/react-start` | Router, [file and server routes](https://tanstack.com/start/latest/docs/framework/react/guide/server-routes) and components |
| Vue Project | `vue` without Nuxt | Components, TS and JS files and active component sections |
| Nuxt | `nuxt` | Page routes, composables, server code, components and active component sections |
| Svelte | `svelte` without SvelteKit | Components and TS or JS sources |
| SvelteKit | `@sveltejs/kit` | [Pages and layouts](https://svelte.dev/docs/kit/routing), [server load modules](https://svelte.dev/docs/kit/load) and endpoints |
| Qwik | `@builder.io/qwik` without Qwik City | Components, sources and event handlers |
| Qwik City | `@builder.io/qwik-city` | File routes, layouts, components, events and route loaders |
| Astro | `astro` | Pages, endpoints, layouts and components |
| SolidJS | `solid-js` without SolidStart | JSX and TSX components and JS or TS sources |
| SolidStart | `@solidjs/start` | Routes, endpoints and components |

For Vue and Nuxt install the [Vue language plugin](../vue). In a Vue
file, **Go to Project File** also finds the top-level script, template
and style blocks, including unsaved changes. This uses the HTML grammar.
If the grammar is unavailable, project files remain available. In Nuxt,
run the package’s prepare script or build to [generate project types](https://nuxt.com/docs/4.x/guide/concepts/typescript)
before following an [auto-import](https://nuxt.com/docs/4.x/guide/concepts/auto-imports).
The Nuxt picker includes both pages and app/pages conventions.

For React projects, use the built-in TSX support, TypeScript language
server and a TSX formatter such as Prettier. Generate TanStack's route
tree by starting the dev server or running the build. Navigation follows
file conventions. It does not evaluate custom router configurations.

For Angular and AnalogJS install Angular's language server and TypeScript
in the package. Use the existing Angular and TypeScript editor support and
the optional Prettier pack. An Angular component should be exported for
template checking. The Angular fixture has an external template, and
the Analog fixture has an inline one.

- **Go to Project File** opens a searchable list in the current package.
  It reads saved files. It skips links, nested packages and common output
  directories and reports when the scan exceeds 20,000 entries.
- **Start Dev Server** runs the first nonempty `dev`, `start` or `serve`
  script. **Build Package** and **Run Test Script** use `build` and `test`.
  These are ordinary user terminals. Use Ctrl+C or close the tab to stop.
  Only run scripts in packages you trust.
- **Find Test Files** lists conventional spec and test filenames and
  `__tests__` sources. Runner plugins handle individual tests, filtering
  and coverage in Testing.
- **Debug Server and Browser** offers local Chrome, Edge and Firefox.
  It launches the dev script and waits for the server's reported URL.
  Stop the group in the debugger to release both processes.

The package manager comes from the project service, with npm for a
package without a declared manager or lockfile. Workspace read, project
queries, debugging, terminal access and npm, pnpm, Yarn and Bun process
grants appear for each pack. The project service checks ownership again
after interactive choices. No script body is used to construct a shell
command. The package manager still executes that body.

For Svelte projects install the [language pack](../svelte-language)
separately. SvelteKit navigation uses the default src/routes directory.
A server breakpoint on the initial route may also stop on the readiness
request. Resume it to let the browser start.

For Qwik 1.x use TypeScript's TSX support with the project's JSX import
source. **Go to Project File** includes [event handlers](https://qwik.dev/docs/components/events/)
such as `onClick$` and variables initialized with `component$` or
`routeLoader$` in the active TSX or JSX file. This checks the syntax
and spelling of the call. It does not resolve import aliases.
Use adapter 0.1.2 for Chrome on macOS with the default src directory.

Install [Astro Language Server](../astro-language) for .astro files. It
uses HTML highlighting for markup and starts the project's `astro-ls`
with its local `node_modules/typescript/lib`. Install TypeScript,
@astrojs/language-server, prettier and prettier-plugin-astro in the app.
Use `language-server/astro-ls` for formatting. The Astro 7 fixture runs
`astro dev --ignore-lock` to keep the server in the debugger's foreground
when the CLI detects an agent. Use a dedicated port if you have another
dev server running.

Use TypeScript with `jsx: "preserve"` and `jsxImportSource: "solid-js"`
for SolidJS and SolidStart. The examples share the SolidJS version
supported by the installed SolidStart and Vite plugins.
