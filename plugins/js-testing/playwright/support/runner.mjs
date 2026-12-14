// Playwright reporter. Keep stdout available for the test's own output.
import { writeFileSync } from "node:fs";

export default class WispReporter {
  errors = [];
  onBegin(config, suite) {
    // --project matches case-insensitively, even across different browsers.
    const names = config.projects.map((project) =>
      project.name.toLocaleLowerCase(),
    );
    if (new Set(names).size !== names.length)
      this.errors.push({ message: "Use unique project names ignoring case." });
    this.suite = suite;
  }
  onStdOut(chunk) {
    process.stdout.write(chunk);
  }
  onStdErr(chunk) {
    process.stderr.write(chunk);
  }
  onError(error) {
    this.errors.push(error);
  }
  onEnd(result) {
    const tests = this.suite?.allTests().map((test) => {
      const project = test.parent.project();
      let spec = test.parent;
      while (spec.parent && spec.type !== "file") spec = spec.parent;
      const file = spec.location?.file ?? test.location.file;
      const last = test.results.at(-1);
      return {
        file,
        line: file === test.location.file ? test.location.line : 1,
        project: project.name,
        browser:
          project.use.channel ??
          project.use.browserName ??
          project.use.defaultBrowserType ??
          "chromium",
        passed: test.ok(),
        skipped: test.outcome() === "skipped",
        error: last?.error?.stack ?? last?.error?.message,
        attachments: test.results.flatMap((attempt) =>
          attempt.attachments.map((item) => item.path).filter(Boolean),
        ),
      };
    });
    writeFileSync(
      process.env.WISP_TEST_REPORT,
      JSON.stringify({
        tests,
        errors: this.errors,
        status: this.errors.length ? "failed" : result.status,
      }),
    );
  }
}
