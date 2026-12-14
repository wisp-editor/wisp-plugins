import { createServer } from 'node:http';
import { greeting } from '@audit/shared';

createServer((request, response) => {
  const name = request.url?.slice(1) || 'Wisp';
  response.setHeader('Access-Control-Allow-Origin', 'http://localhost:3000');
  response.end(greeting(name));
}).listen(4312, '127.0.0.1');
