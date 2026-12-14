// DAP uses byte counts, including for non-ASCII file names and output.
const limit = 8 * 1024 * 1024;
export function reader(receive, requestsOnly = true) {
  let buffer = Buffer.alloc(0);
  return (chunk) => {
    buffer = Buffer.concat([buffer, chunk]);
    for (;;) {
      const end = buffer.indexOf("\r\n\r\n");
      if (end < 0 && buffer.length <= 8192) return;
      if (end < 0 || end > 8192) throw Error("Invalid DAP header");
      const size = Number(
        /^Content-Length:\s*(\d+)\s*$/im.exec(
          buffer.toString("ascii", 0, end),
        )?.[1],
      );
      if (!Number.isSafeInteger(size) || size > limit)
        throw Error("Invalid DAP length");
      if (buffer.length < end + 4 + size) return;
      const message = JSON.parse(
        buffer.toString("utf8", end + 4, end + 4 + size),
      );
      buffer = buffer.subarray(end + 4 + size);
      if (!requestsOnly || message.type === "request") receive(message);
    }
  };
}

export function endpoint(value) {
  // Never follow a host, credentials or a URL emitted by application code.
  const match =
    /^ws:\/\/(?:127\.0\.0\.1|localhost):(\d{1,5})\/([a-zA-Z0-9_-]+)$/.exec(
      value,
    );
  if (!match || +match[1] < 1 || +match[1] > 65535)
    throw Error("Expected a loopback inspector URL");
  return "ws://127.0.0.1:" + match[1] + "/" + match[2];
}

export async function connect(address, notify, closed) {
  const socket = new WebSocket(endpoint(address));
  let sequence = 0;
  const pending = new Map();
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      socket.close();
      reject(Error("Inspector timed out"));
    }, 5000);
    socket.onopen = () => {
      clearTimeout(timer);
      resolve();
    };
    socket.onerror = () => {
      clearTimeout(timer);
      reject(Error("Cannot connect to inspector"));
    };
  });
  socket.onclose = () => {
    for (const entry of pending.values())
      entry.reject(Error("Inspector closed"));
    closed();
  };
  socket.onmessage = ({ data }) => {
    try {
      const msg = JSON.parse(data);
      if (msg.method) notify(msg.method, msg.params ?? {});
      else if (msg.error) pending.get(msg.id)?.reject(Error(msg.error.message));
      else pending.get(msg.id)?.resolve(msg.result);
    } catch {
      socket.close();
    }
  };
  return {
    close() {
      socket.close();
    },
    call(method, params = {}) {
      if (socket.readyState !== WebSocket.OPEN)
        return Promise.reject(Error("Inspector disconnected"));
      const id = ++sequence;
      const { resolve, reject, promise } = Promise.withResolvers();
      pending.set(id, { resolve, reject });
      const timer = setTimeout(
        () => reject(Error(method + " timed out")),
        5000,
      );
      socket.send(JSON.stringify({ id, method, params }));
      return promise.finally(() => {
        clearTimeout(timer);
        pending.delete(id);
      });
    },
  };
}
