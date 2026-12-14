import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
  retries: 2,
  testDir: "tests",
  projects: [
    { name: "", use: { browserName: "chromium", channel: "chrome" } },
    { name: "gecko", use: devices["Desktop Firefox"] },
  ],
  use: { screenshot: "only-on-failure", trace: "on-first-retry" },
});
