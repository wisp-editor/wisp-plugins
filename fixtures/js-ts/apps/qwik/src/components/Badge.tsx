import { component$, useSignal } from "@builder.io/qwik";

export const Badge = component$<{ caption: string }>((props) => {
  const count = useSignal(0);
  return (
    <button
      onClick$={() => {
        count.value++;
      }}
    >
      {props.caption} {count.value}
    </button>
  );
});
