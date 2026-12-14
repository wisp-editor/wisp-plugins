import { test } from "@playwright/test";

export function register() {
  test("a separate spec", async ({ page }) => {
    await page.setContent("<p>Another test</p>");
  });
}
