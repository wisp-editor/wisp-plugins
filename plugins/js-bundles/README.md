# Optional JavaScript bundles

Build just the groups you need. Start in the repository root with
the pinned Rust toolchain, the wasm32-wasip2 target, Node 24 and npm.

~~~sh
cargo build --locked -p wisp_plugin_cli
node plugins/js-bundles/build.mjs
node plugins/js-bundles/build.mjs mixed browser-tests
~~~

The first Node command lists available groups. The second builds two.
Use `--all` for every group. The builder runs Wisp's build, check and
pack commands once per plugin, writes the individual archives to
target/js-audit and prints a new output directory under target/js-bundles.
Every folder includes [installation instructions](INSTALL.md) and SHA-256
checksums. The two debug launchers share a separate offline npm tarball.
The builder leaves the user's profile and project dependencies untouched.

| Group | What to choose it for |
| --- | --- |
| mixed | Angular, Next.js, package commands, script and browser debugging, ESLint, Prettier, Jest and Vitest |
| runtime | Project and package commands plus Node, Bun, Deno and browser debugging |
| tools | ESLint, Prettier, Biome, Oxlint and Oxfmt |
| angular | Angular and AnalogJS with Prettier |
| react | React, Next.js, React Router and TanStack Start |
| vue | Vue language support, section navigation and Nuxt |
| svelte | Svelte language support and SvelteKit |
| qwik | Qwik and Qwik City |
| astro | Astro language and project tools |
| solid | SolidJS and SolidStart |
| unit-tests | Jest, Vitest, Mocha, Node Test Runner, Bun Test and Deno Test |
| browser-tests | Playwright and Cypress |

Shared archives have the same plugin IDs in every group. Install each
once. Framework groups include project resolution and browser debugging.
Each plugin has independent approval and update settings. Turning off a
project service affects its consumers. Turning off one test provider
leaves the others available. The built-in TypeScript and Angular servers
and js-debug remain separate. To stop using a configured formatter,
clear its selection before disabling it. Wisp refuses to run a different
executable on behalf of an unavailable explicit selection.

See [package management](../js-packages/README.md), [frameworks](../frameworks/README.md),
[test providers](../js-testing/README.md), [runtime debugging](../js-runtime/README.md)
and [browser debugging](../js-browser/README.md) for configuration and limits.
The [mixed fixture](../../fixtures/js-ts/README.md) describes the live checks.
