import { createFileRoute } from '@tanstack/react-router';

export const Route = createFileRoute('/greeting')({
  server: {
    handlers: {
      GET() {
        return new Response('TanStack Start');
      },
    },
  },
});
