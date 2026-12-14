// The list CLI joins suites with " > ", which can also occur in a title.
// Keep the actual segments for exact filtering and JSON result matching.
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const entry = pathToFileURL(
  join(process.cwd(), "node_modules/vitest/dist/node.js"),
);
const { createVitest } = await import(entry);
const vitest = await createVitest("test", {
  watch: false,
  includeTaskLocation: true,
});
try {
  const { testModules, unhandledErrors } = await vitest.collect();
  if (unhandledErrors.length) throw unhandledErrors[0];
  const rows = [];
  for (const file of testModules) {
    const [error] = file.errors();
    if (error) throw error;
    for (const test of file.children.allTests()) {
      const titles = [test.name];
      for (
        let parent = test.parent;
        parent.type === "suite";
        parent = parent.parent
      ) {
        titles.unshift(parent.name);
      }
      rows.push({ file: file.moduleId, titles, location: test.location });
    }
  }
  console.log(JSON.stringify(rows));
} finally {
  await vitest.close();
}
