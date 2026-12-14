import angular from '@analogjs/vite-plugin-angular';
import analog from '@analogjs/platform';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [angular(), analog({ server: { entry: 'src/server/entry.ts' } })],
  build: { sourcemap: true },
});
