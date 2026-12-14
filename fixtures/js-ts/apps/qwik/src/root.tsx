import { component$, useVisibleTask$ } from "@builder.io/qwik";
import { Badge } from "./components/Badge";

export default component$(() => {
  useVisibleTask$(async () => {
    const { show } = await import("./client");
    show("Wisp");
  });
  return (
    <>
      <head>
        <title>Qwik</title>
      </head>
      <body>
        <Badge caption="Wisp" />
      </body>
    </>
  );
});
