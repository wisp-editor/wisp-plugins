<script setup lang="ts">
const title = useGreeting();
</script>

<template>
  <h1>{{ title }}</h1>
</template>

<style scoped>
h1 {
  color: teal;
}
</style>
