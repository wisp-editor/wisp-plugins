import { component$, useVisibleTask$ } from "@builder.io/qwik";
import { routeLoader$ } from "@builder.io/qwik-city";
import { Badge } from "../components/Badge";

export const useGreeting = routeLoader$(() => {
  return "Hello";
});

export default component$(() => {
  const greeting = useGreeting();
  useVisibleTask$(async () => {
    const { show } = await import("../client");
    show(greeting.value);
  });
  return <Badge caption={greeting.value} />;
});
