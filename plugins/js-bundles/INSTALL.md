# Install a Wisp JavaScript bundle

Use a Wisp build with plugin API 2.13. In **Plugins → Install from File**
choose the .wisp files you want. If included, install js-project first.
Review each permission request. You can skip files and update or disable
plugins individually. Code plugins can also be turned off for just this
project. A framework's project commands need js-project. Its browser
debug command needs js-browser.

The SHA256SUMS file lets you check local copies with
`shasum -a 256 -c SHA256SUMS` from this folder. It does not authenticate
the publisher. Obtain these files from a trusted source.

Groups with js-runtime or js-browser include a separate Node 24+ command
package for Bun, Deno and coordinated browser debugging. To install it
from a group containing the .tgz on macOS or Linux, run

~~~sh
npm install --prefix "$HOME/.local/wisp-js" --ignore-scripts --offline ./wisp-js-inspector-*.tgz
export PATH="$HOME/.local/wisp-js/node_modules/.bin:$PATH"
~~~

Install js-debug in Wisp for Node. For coordinated browser debugging,
set WISP_JS_DEBUG to the absolute path of js-debug's src/dapDebugServer.js.
For Firefox also set WISP_FIREFOX_DEBUG to the Firefox debug adapter's
dist/adapter.bundle.js. Launch Wisp with that environment.

Install project tools and browsers separately. Review project scripts
before trusting the folder. Enable only the intended formatter and save
actions per language or project.
