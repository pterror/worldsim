// The WebSocket connection: requests with replies matched by id, and pushes delivered to a handler.
//
// The server answers each request once, after any pushes the request caused, so by the time a reply
// resolves its promise every push that led to it has been handled.

export class Connection {
  constructor(url, onPush, onStatus) {
    this.url = url;
    this.onPush = onPush;
    this.onStatus = onStatus;
    this.nextId = 1;
    this.pending = new Map();
    this.ws = null;
  }

  open() {
    return new Promise((resolve, reject) => {
      this.onStatus('connecting');
      const ws = new WebSocket(this.url);
      this.ws = ws;
      // Leaving the page hands the player back to the simulation at once, even if the browser keeps the page
      // in its back/forward cache.
      addEventListener('pagehide', () => ws.close(), { once: true });
      ws.onopen = () => {
        this.onStatus('open');
        resolve();
      };
      ws.onerror = () => reject(new Error(`cannot connect to ${this.url}`));
      ws.onclose = () => {
        this.onStatus('closed');
        for (const { reject } of this.pending.values()) reject(new Error('connection closed'));
        this.pending.clear();
      };
      ws.onmessage = (m) => this.receive(JSON.parse(m.data));
    });
  }

  receive(msg) {
    if (msg.id !== undefined && this.pending.has(msg.id)) {
      const { resolve } = this.pending.get(msg.id);
      this.pending.delete(msg.id);
      resolve(msg);
      return;
    }
    this.onPush(msg);
  }

  /** Sends a request; resolves with its reply. Rejects on `error` replies. */
  request(body) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
        reject(new Error('not connected'));
        return;
      }
      this.pending.set(id, {
        resolve: (msg) => (msg.type === 'error' ? reject(new Error(msg.message)) : resolve(msg)),
        reject,
      });
      this.ws.send(JSON.stringify({ ...body, id }));
    });
  }
}
