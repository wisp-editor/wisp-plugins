import { onMount } from "solid-js";
import { Badge } from "../Badge";

export default function Home() {
  onMount(async () => {
    const reply = await fetch("/greeting");
    document.title = await reply.text();
  });
  return <Badge caption="SolidStart" />;
}
