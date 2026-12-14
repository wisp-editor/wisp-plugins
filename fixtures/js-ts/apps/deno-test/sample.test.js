// Deno supplies its test API globally.
import { add } from "./answer.js";

Deno.test("adds (two)", async () => {
  await new Promise((resolve) => setTimeout(resolve, 100));
  const answer = add(20, 22);
  if (answer !== 42) throw new Error("wrong answer");
});

Deno.test("second", () => {
  if (add(2, 2) !== 4) throw new Error("wrong sum");
});
