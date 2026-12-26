const PROTOCOL = 1;
const MAX_DELAY = 15000;

export class OracleError extends Error {
  constructor({ code, message }) {
    super(message);
    this.code = code;
  }
}

async function failure(response) {
  const error = await response.json().catch(() => null);
  return new OracleError({
    code: error?.code ?? "unavailable",
    message: error?.message ?? `The oracle answered with status ${response.status}.`,
  });
}

export async function whoAmI() {
  const response = await fetch("web/session", { cache: "no-store" });
  if (response.status === 401) return null;
  if (!response.ok) throw await failure(response);
  return response.json();
}

export async function signIn(link, label) {
  const response = await fetch("web/session", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ link, label }),
  });
  if (!response.ok) throw await failure(response);
}

export async function signOut() {
  const response = await fetch("web/session", { method: "DELETE" });
  if (!response.ok) throw await failure(response);
}

export class Client {
  #socket = null;
  #pending = new Map();
  #next = 1;
  #delay = 1000;
  #timer = 0;
  #stopped = false;
  #handlers;

  constructor(handlers) {
    this.#handlers = handlers;
  }

  start() {
    this.#stopped = false;
    this.#open();
  }

  stop() {
    this.#stopped = true;
    clearTimeout(this.#timer);
    this.#socket?.close();
  }

  call(type, fields = {}) {
    if (this.#socket?.readyState !== WebSocket.OPEN) {
      return Promise.reject(new Error("The oracle is not connected."));
    }
    const id = this.#next++;
    return new Promise((resolve, reject) => {
      this.#pending.set(id, { resolve, reject });
      this.#send({ type: "request", id, command: { type, ...fields } });
    });
  }

  #send(message) {
    this.#socket.send(JSON.stringify(message));
  }

  #open() {
    const url = new URL("web/socket", document.baseURI);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    url.hash = "";
    const socket = new WebSocket(url);
    this.#socket = socket;
    socket.onopen = () => this.#send({ type: "hello", version: PROTOCOL, client: "web" });
    socket.onmessage = ({ data }) => this.#receive(JSON.parse(data));
    socket.onclose = () => this.#closed();
  }

  #receive(message) {
    switch (message.type) {
      case "hello":
        this.#delay = 1000;
        this.#handlers.opened(message);
        break;
      case "response": {
        const pending = this.#pending.get(message.id);
        this.#pending.delete(message.id);
        if (message.error) pending?.reject(new OracleError(message.error));
        else pending?.resolve(message.result);
        break;
      }
      case "event":
        this.#handlers.event(message.event);
        break;
    }
  }

  #closed() {
    for (const { reject } of this.#pending.values()) {
      reject(new Error("The connection to the oracle closed."));
    }
    this.#pending.clear();
    if (this.#stopped) return;
    this.#handlers.closed();
    this.#timer = setTimeout(() => this.#retry(), this.#delay);
    this.#delay = Math.min(this.#delay * 2, MAX_DELAY);
  }

  async #retry() {
    try {
      if (!(await whoAmI())) {
        this.stop();
        this.#handlers.signedOut();
        return;
      }
    } catch {
      this.#closed();
      return;
    }
    if (!this.#stopped) this.#open();
  }
}
