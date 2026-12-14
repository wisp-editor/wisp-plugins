// Run the project's own Cypress on one spec. Direct cleanup and media
// writes to this invocation's private folder, away from earlier reports.
import { writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
const [spec, browser, output] = process.argv.slice(2);
const require = createRequire(resolve("package.json"));
const cypress = require("./node_modules/cypress");
const result = await cypress.run({
  project: process.cwd(),
  spec,
  browser,
  headless: true,
  config: {
    screenshotsFolder: join(output, "screenshots"),
    videosFolder: join(output, "videos"),
    downloadsFolder: join(output, "downloads"),
  },
});
if (!result.runs?.length)
  throw new Error(result.message ?? "Cypress returned no spec");
const tests = result.runs.flatMap((run) => {
  const attachments = [
    ...(run.screenshots ?? []).map((shot) => shot.path),
    run.video,
  ].filter(Boolean);
  return run.tests.map((test) => ({
    file: run.spec.absolute,
    project: browser,
    passed: test.state === "passed",
    skipped: ["pending", "skipped"].includes(test.state),
    // Cypress maps webpack stack frames to project-relative paths.
    error: test.displayError?.replaceAll(
      "/./" + run.spec.relative + ":",
      run.spec.absolute + ":",
    ),
    attachments,
  }));
});
writeFileSync(
  process.env.WISP_TEST_REPORT,
  JSON.stringify({
    tests,
    status: result.totalFailed || result.failures ? "failed" : "passed",
  }),
);
