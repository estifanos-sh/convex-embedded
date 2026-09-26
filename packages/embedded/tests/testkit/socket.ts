/**
 * A real WebSocket endpoint the transport tests connect to over the loopback interface.
 *
 * @remarks
 * The transport opens `globalThis.WebSocket`, and Node ships a spec-compliant one, so the only
 * thing a test has to supply is a server. Substituting a fake client is what let a reserved close
 * code be certified as correct: `close(1009)` throws `InvalidAccessError` on a real socket and on
 * nothing else, the close reason is capped at 123 UTF-8 bytes by the client rather than the server,
 * and a fake that never fires `onclose` leaves the whole reconnect path unexercised. Everything
 * here is a real socket on both ends; only the server's replies are scripted.
 *
 * @internal
 */
import { createServer, type IncomingMessage, type Server } from "node:http";
import type { AddressInfo } from "node:net";

import { WebSocketServer, type WebSocket as ServerSocket } from "ws";

/** One accepted connection, from the server's side. */
export interface ScriptedConnection {
  /** The headers of the handshake request that opened this connection. */
  readonly headers: IncomingMessage["headers"];
  /** Close frames this connection observed, in arrival order. */
  readonly closes: ReadonlyArray<{ code: number; reason: string }>;
  /** Text frames the client actually put on the wire, in order. */
  readonly received: readonly string[];
  /** Resolves once the client has closed this connection. */
  closed(): Promise<{ code: number; reason: string }>;
  /** Push one text frame to the client. */
  send(message: string): void;
  /** Drop the client the way a deployment does, firing a real `onclose`. */
  terminate(code: number, reason: string): void;
  /** Resolves once the client has sent `count` frames. */
  waitForReceived(count: number): Promise<readonly string[]>;
}

/** A loopback WebSocket server whose replies the test writes. */
export interface ScriptedSocketServer {
  /** Every connection the transport has opened, in order. */
  readonly connections: readonly ScriptedConnection[];
  close(): Promise<void>;
  /** Resolves with connection `index` once the transport has opened it. */
  connection(index: number): Promise<ScriptedConnection>;
  readonly url: string;
}

/** Start a scripted server and hand it to `run`, closing it however `run` ends. */
export async function withScriptedSocketServer(
  run: (server: ScriptedSocketServer) => Promise<void>,
): Promise<void> {
  const server = await startScriptedSocketServer();
  try {
    await run(server);
  } finally {
    await server.close();
  }
}

async function startScriptedSocketServer(): Promise<ScriptedSocketServer> {
  const http: Server = createServer();
  const sockets = new WebSocketServer({ server: http });
  const connections: ScriptedConnection[] = [];
  const pending: Array<() => void> = [];

  sockets.on("connection", (socket: ServerSocket, request: IncomingMessage) => {
    connections.push(trackConnection(socket, request));
    for (const wake of pending.splice(0)) wake();
  });

  await new Promise<void>((done) => http.listen(0, "127.0.0.1", done));
  const address = http.address() as AddressInfo | null;
  if (address === null) throw new Error("The scripted socket server has no port.");

  return {
    connections,
    close: async () => {
      for (const socket of sockets.clients) socket.terminate();
      await new Promise<void>((done) => sockets.close(() => done()));
      await new Promise<void>((done) => http.close(() => done()));
    },
    connection: async (index) => {
      while (connections.length <= index) {
        await new Promise<void>((wake) => pending.push(wake));
      }
      return connections[index]!;
    },
    url: `ws://127.0.0.1:${address.port}`,
  };
}

function trackConnection(socket: ServerSocket, request: IncomingMessage): ScriptedConnection {
  const closes: Array<{ code: number; reason: string }> = [];
  const received: string[] = [];
  const waiters: Array<() => void> = [];
  const wake = (): void => {
    for (const waiter of waiters.splice(0)) waiter();
  };

  socket.on("message", (data: unknown) => {
    received.push(String(data));
    wake();
  });
  socket.on("close", (code: number, reason: Buffer) => {
    closes.push({ code, reason: reason.toString("utf8") });
    wake();
  });

  return {
    closes,
    headers: request.headers,
    received,
    closed: async () => {
      while (closes.length === 0) await new Promise<void>((woken) => waiters.push(woken));
      return closes[0]!;
    },
    send: (message) => socket.send(message),
    terminate: (code, reason) => socket.close(code, reason),
    waitForReceived: async (count) => {
      while (received.length < count) await new Promise<void>((woken) => waiters.push(woken));
      return received;
    },
  };
}
