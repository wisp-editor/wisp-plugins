import '@angular/compiler';
import { createAnalogRequestHandler } from '@analogjs/router/server';

const handle = createAnalogRequestHandler();
export default {
  async fetch(request: Request) {
    if (new URL(request.url).pathname === '/api/greeting') {
      const name = 'Analog';
      return new Response(name);
    }
    return (await handle(request)) ?? new Response('Missing', { status: 404 });
  },
};
