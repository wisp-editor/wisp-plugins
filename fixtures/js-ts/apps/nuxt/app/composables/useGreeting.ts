export function useGreeting() {
  const title = ref("Wisp");
  onMounted(async () => {
    title.value = await $fetch<string>("/api/greeting");
  });
  return title;
}
