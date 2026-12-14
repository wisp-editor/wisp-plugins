describe("page", () => {
  it("has a title", () => {
    cy.visit("index.html");
    cy.title().then((title) => expect(title).to.equal("Wisp"));
  });
});
