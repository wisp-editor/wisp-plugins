type PageTitle = string;

async function greet() {
  const reply = await fetch("/greeting");
  const title: PageTitle = await reply.text();
  document.title = title;
}

void greet();
