import { createServer, request, type IncomingMessage } from "node:http";
import type { AddressInfo, Socket } from "node:net";

import { afterEach, describe, expect, test } from "vitest";

import { Partition } from "../testkit/partition";

/** A deployment stand-in that answers every request and upgrade with the `Host` it was sent. */
class Echo {
  private readonly server = createServer((incoming, outgoing) =>
    outgoing.end(incoming.headers.host ?? ""),
  );
  url = "";

  constructor() {
    this.server.on("upgrade", (incoming: IncomingMessage, socket: Socket) => {
      socket.end(
        `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n${incoming.headers.host ?? ""}`,
      );
    });
  }

  async open(): Promise<void> {
    await new Promise<void>((done) => this.server.listen(0, "127.0.0.1", done));
    const address: AddressInfo | string | null = this.server.address();
    if (address === null || typeof address === "string") throw new Error("no echo port");
    this.url = `http://127.0.0.1:${address.port}`;
  }

  async close(): Promise<void> {
    this.server.closeAllConnections();
    await new Promise<void>((done) => this.server.close(() => done()));
  }
}

async function get(url: string): Promise<string> {
  const outgoing = request(url);
  outgoing.end();
  const answer = await new Promise<IncomingMessage>((done, fail) => {
    outgoing.on("response", done);
    outgoing.on("error", fail);
  });
  let body = "";
  for await (const chunk of answer) body += String(chunk);
  return body;
}

async function upgrade(url: string): Promise<string> {
  const outgoing = request(url, { headers: { Connection: "Upgrade", Upgrade: "websocket" } });
  outgoing.end();
  const { socket, head } = await new Promise<{ socket: Socket; head: Buffer }>((done, fail) => {
    outgoing.on("upgrade", (_answer, socket, head) => done({ socket, head }));
    outgoing.on("error", fail);
  });
  let body = String(head);
  for await (const chunk of socket) body += String(chunk);
  return body;
}

const opened: { close(): Promise<void> }[] = [];

afterEach(async () => {
  for (const closable of opened.splice(0).reverse()) await closable.close();
});

describe("the partition proxy", () => {
  test("names the deployment's own host on requests and upgrades, as a hosted URL needs", async () => {
    const echo = new Echo();
    await echo.open();
    opened.push(echo);
    const partition = await Partition.open(echo.url);
    opened.push(partition);
    const host = new URL(echo.url).host;
    expect(await get(partition.url)).toBe(host);
    expect(await upgrade(partition.url)).toBe(host);
  });

  test("refuses every request while down and forwards again once up", async () => {
    const echo = new Echo();
    await echo.open();
    opened.push(echo);
    const partition = await Partition.open(echo.url);
    opened.push(partition);
    partition.down();
    await expect(get(partition.url)).rejects.toThrow();
    partition.up();
    expect(await get(partition.url)).toBe(new URL(echo.url).host);
  });
});
