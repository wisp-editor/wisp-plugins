import { describe, expect, test } from "vitest";
import { greeting } from "./index";

describe("greeting", () => {
  test("uses the supplied name", () => {
    const message = greeting("Wisp");
    expect(message).toBe("Hello, Wisp");
  });

  test("renders > (a greeting)", () => {
    expect(greeting("team")).toMatchSnapshot();
  });
});
