import { expect, test } from "@playwright/test";

test("has a title", async ({ page }) => {
  await page.setContent("<title>Wisp</title>");
  expect(await page.title()).toBe("Wisp");
});
