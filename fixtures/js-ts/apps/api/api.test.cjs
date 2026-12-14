const { nameOf } = require("./path.cjs");

test("reads the request path", () => {
  const name = nameOf("http://localhost/Wisp");
  expect(name).toBe("Wisp");
});

test("renders a name", () => {
  expect(nameOf("http://localhost/team")).toMatchSnapshot();
});
