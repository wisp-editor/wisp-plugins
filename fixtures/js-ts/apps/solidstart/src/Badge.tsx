import { createSignal } from "solid-js";

export function Badge(props: { caption: string }) {
  const [count, setCount] = createSignal(0);
  return (
    <button
      classList={{ active: count() > 0 }}
      onClick={() => setCount(count() + 1)}
    >
      {props.caption} {count()}
    </button>
  );
}
