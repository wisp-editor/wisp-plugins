type PageTitle = string;

export function show(text: PageTitle) {
  document.title = text;
  const badge = document.querySelector("button");
  if (badge) badge.setAttribute("aria-label", text);
}
