import { it } from "mocha";
import { add } from "./answer.js";
it("adds (two)", async () => {
  console.log("checking the answer");
  await new Promise((resolve) => setTimeout(resolve, 100));
  const answer = add(20, 22);
  if (answer !== 42) throw new Error("wrong answer");
});

it("second", () => {
  if (add(2, 2) !== 4) throw new Error("wrong sum");
});
