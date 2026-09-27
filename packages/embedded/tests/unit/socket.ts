import { describe, expect, test } from "vitest";

import { Host } from "../../src/storage/host";
import { SocketTransport, type SocketIngress } from "../../src/storage/socket";
import { RecordingIngress } from "../testkit/ingress";
import { withScriptedSocketServer } from "../testkit/socket";

/** The recording ingress behind a bridge's asynchronous calls, the first frame answered last. */
class SlowIngress implements SocketIngress {
  private first = true;

  constructor(readonly recorded: RecordingIngress) {}

  async frame(message: string): Promise<boolean> {
    if (this.first) {
      this.first = false;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    return this.recorded.frame(message);
  }

  async closed(reason: string): Promise<void> {
    this.recorded.closed(reason);
  }

  async wake(): Promise<void> {
    this.recorded.wake();
  }
}

describe("SocketTransport", () => {
  test("hands every frame to the client in arrival order, one call at a time", async () => {
    await withScriptedSocketServer(async (server) => {
      const recorded = new RecordingIngress();
      const transport = new SocketTransport(new SlowIngress(recorded), {});
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      const connection = await server.connection(0);
      await transport.send({ message: '{"type":"Connect"}' });
      await expect(connection.waitForReceived(1)).resolves.toEqual(['{"type":"Connect"}']);

      connection.send('{"type":"Ping","n":1}');
      connection.send('{"type":"Ping","n":2}');
      connection.terminate(4000, "deployment went away");

      await expect(recorded.settled(3)).resolves.toEqual([
        { kind: "frame", message: '{"type":"Ping","n":1}' },
        { kind: "frame", message: '{"type":"Ping","n":2}' },
        { kind: "closed", reason: "deployment went away" },
      ]);
      await transport.close();
    });
  });

  test("opens its socket with the Convex-Client header", async () => {
    await withScriptedSocketServer(async (server) => {
      const transport = new SocketTransport(new SlowIngress(new RecordingIngress()), {});
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      const connection = await server.connection(0);
      expect(connection.headers["convex-client"]).toBe("convex-embedded-test");
      await transport.close();
    });
  });

  test("closes the socket and reports the refusal when the client refuses a frame", async () => {
    await withScriptedSocketServer(async (server) => {
      const recorded = new RecordingIngress();
      recorded.refuse();
      const transport = new SocketTransport(new SlowIngress(recorded), {});
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      const connection = await server.connection(0);

      connection.send('{"type":"Ping"}');

      await expect(connection.closed()).resolves.toEqual({
        code: 4009,
        reason: "invalid server message",
      });
      await expect(recorded.settled(1)).resolves.toEqual([
        { kind: "closed", reason: "websocket transport input limit exceeded" },
      ]);
      await expect(transport.send({ message: "{}" })).rejects.toThrow("not connected");
    });
  });

  test("a new connect drops the old socket without reporting it", async () => {
    await withScriptedSocketServer(async (server) => {
      const recorded = new RecordingIngress();
      const transport = new SocketTransport(new SlowIngress(recorded), {});
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      const first = await server.connection(0);
      await transport.connect({ url: server.url, convexClientHeader: "convex-embedded-test" });
      await first.closed();
      const second = await server.connection(1);

      second.send('{"type":"Ping"}');

      await expect(recorded.settled(1)).resolves.toEqual([
        { kind: "frame", message: '{"type":"Ping"}' },
      ]);
      await transport.close();
    });
  });

  test("a connect the host cannot open rejects", async () => {
    const transport = new SocketTransport(new SlowIngress(new RecordingIngress()), {
      operationTimeoutMs: 1_000,
    });
    await expect(
      transport.connect({
        url: "ws://127.0.0.1:1/api/sync",
        convexClientHeader: "convex-embedded-test",
      }),
    ).rejects.toThrow();
  });

  test("an armed wake reaches the client once its delay has passed", async () => {
    const recorded = new RecordingIngress();
    const transport = new SocketTransport(new SlowIngress(recorded), {});
    transport.armWake({ delayMs: 10 });
    await expect(recorded.settled(1)).resolves.toEqual([{ kind: "wake" }]);
    transport.armWake({ delayMs: 60_000 });
    await transport.close();
  });

  test("a send without an open socket is a replication failure", async () => {
    const transport = new SocketTransport(new SlowIngress(new RecordingIngress()), {});
    await expect(transport.send({ message: "{}" })).rejects.toThrow(
      expect.objectContaining({ code: "EMBEDDED_REPLICATION" }),
    );
  });
});

describe("Host", () => {
  test("a remote client started without auth or a transport is offline", async () => {
    const host = new Host();
    const offline = expect.objectContaining({ code: "EMBEDDED_OFFLINE" });
    await expect(host.auth(false)).rejects.toThrow(offline);
    expect(() => host.connect("ws://example.test", "test")).toThrow(offline);
  });
});
