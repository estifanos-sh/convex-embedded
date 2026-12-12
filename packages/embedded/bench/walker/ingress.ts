/**
 * The ingress gates (H3, H10): a store's `Loop` takes `n` and `10n` turns, each handing the core
 * one inbound frame, over a counting artifact. Each gate counts what the turns spend writing their
 * inputs: the bytes of the input buffers the turns were handed, which stay those of one buffer
 * kept across turns, and the moves of a frame's text behind its length, which stay none. Each is
 * one `gate` line, as `run.ts --race scale` reads it.
 */
import { EmbeddedClient } from "../../src/client/client";
import { handle } from "../../src/client/handle";
import { EmbeddedClosedError, EmbeddedError } from "../../src/lib/error";
import { Signal } from "../../src/lib/signal";
import { tmpdir } from "node:os";

import { StoreHandle } from "../../src/native/handle";
import { FileSlot } from "../../src/node/slot";
import { Session } from "../../src/peer/session";
import { Host } from "../../src/storage/host";
import { Loop, type CoreAddon } from "../../src/storage/loop";
import type { Shared } from "../../src/storage/peer";
import type { Line, LineEvents } from "../../src/storage/socket";
import { PrimedDialer } from "../../src/worker/dialer";
import type { Spec } from "../../../platforms/react-native/specs/NativeConvexEmbedded";
import type { Closed } from "../../../../docs/spec/runtime/hermes.yaml";
import type { Settled } from "../../../../docs/spec/storage/close.md";
import type { Early } from "../../../../docs/spec/sync/driver.yaml";
import type { Handle } from "../../../../docs/spec/sync/peers.yaml";

interface Counts {
  bytes: number;
  moves: number;
}

/** An artifact whose core answers every exchange idle, noting the buffers its inputs came in. */
class Counted implements CoreAddon {
  readonly buffers = new Set<ArrayBufferLike>();
  private exchanged: (() => void) | undefined;

  get bytes(): number {
    let bytes = 0;
    for (const buffer of this.buffers) bytes += buffer.byteLength;
    return bytes;
  }

  call(): Uint8Array {
    return Uint8Array.of(0);
  }

  exchange(_monoMs: number, _wallMs: number, inputs: Uint8Array): Uint8Array {
    this.buffers.add(inputs.buffer);
    this.exchanged?.();
    return Uint8Array.of(0, 0, 0);
  }

  close(): void {}

  /** Resolves once the next exchange ran. */
  next(): Promise<void> {
    return new Promise((resolve) => {
      this.exchanged = resolve;
    });
  }
}

export class IngressCost {
  static async run(turns: number): Promise<Counts> {
    const addon = new Counted();
    const loop = new Loop(addon, new Host("Bench", new FileSlot(tmpdir())));
    const copy = Uint8Array.prototype.copyWithin;
    let moves = 0;
    Uint8Array.prototype.copyWithin = function (this: Uint8Array, ...args) {
      moves += 1;
      return copy.apply(this, args);
    };
    try {
      for (let turn = 0; turn < turns; turn++) {
        const exchanged = addon.next();
        // A short ASCII frame, whose most UTF-8 length needs a wider prefix than its own (H10).
        loop.give({ kind: "frame", socket: 1, text: `${"x".repeat(96)}${turn % 10}` });
        await exchanged;
      }
    } finally {
      Uint8Array.prototype.copyWithin = copy;
    }
    // Its core answers no close, so the loop is ended as a failed one is, which frees its ports.
    loop.client.close(new EmbeddedClosedError("the gate ended"));
    await loop.close();
    return { bytes: addon.bytes, moves };
  }

  /** {@link Handle} {@link Settled} */
  static async sessionClose(): Promise<number> {
    const signal = new Signal<Shared>({ open: true, links: 0 });
    const release = Promise.withResolvers<void>();
    let shareCalls = 0;
    const client: EmbeddedClient = Object.create(EmbeddedClient.prototype);
    Reflect.set(client, handle, {
      session: {
        get: () => signal.get(),
        subscribe: (cb: (next: Shared) => void) => signal.subscribe(cb),
        share: (open: boolean) => {
          if (open) return Promise.resolve();
          shareCalls += 1;
          return release.promise;
        },
      },
    });
    const session = await Session.open(client);
    let settledEarly = false;
    const first = session.close();
    const second = session.close().then(
      () => {
        settledEarly = true;
        return "resolved";
      },
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    await Promise.resolve();
    await Promise.resolve();
    const early = settledEarly;
    release.reject(new EmbeddedError("EMBEDDED_RUNTIME", "share-failed"));
    const firstOutcome = await first.then(
      () => "resolved",
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    const secondOutcome = await second;
    const thirdOutcome = await session.close().then(
      () => "resolved",
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    let failures = 0;
    if (early) failures += 1;
    if (shareCalls !== 1) failures += 1;
    if (firstOutcome !== "share-failed") failures += 1;
    if (secondOutcome !== "share-failed") failures += 1;
    if (thirdOutcome !== "share-failed") failures += 1;
    return failures;
  }

  /** {@link Closed} {@link Settled} */
  static async handleClose(): Promise<number> {
    const release = Promise.withResolvers<void>();
    let stopCalls = 0;
    let nativeCloseCalls = 0;
    const native: Spec = {
      admit: () => undefined,
      open: async () => 42,
      remove: async () => undefined,
      call: async () => new ArrayBuffer(0),
      give: () => undefined,
      value: () => [],
      place: async () => "",
      resolve: (path) => path,
      random: () => undefined,
      exportFile: async () => null,
      releaseFile: () => undefined,
      importBlob: async () => undefined,
      exportBlob: async () => null,
      close: () => {
        nativeCloseCalls += 1;
        return release.promise;
      },
      memory: () => ({}),
      hold: () => undefined,
      resume: () => undefined,
    };
    const store = await StoreHandle.open(native, new Host("Bench"), tmpdir(), "id", undefined);
    Reflect.set(store.client, "ask", async (input: { kind: string }) => {
      if (input.kind === "stop") stopCalls += 1;
    });
    let settledEarly = false;
    const first = store.close();
    const second = store.close().then(
      () => {
        settledEarly = true;
        return "resolved";
      },
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    await Promise.resolve();
    await Promise.resolve();
    const early = settledEarly;
    release.reject(new EmbeddedError("EMBEDDED_RUNTIME", "close-failed"));
    const firstOutcome = await first.then(
      () => "resolved",
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    const secondOutcome = await second;
    const thirdOutcome = await store.close().then(
      () => "resolved",
      (error: unknown) => (error instanceof Error ? error.message : String(error)),
    );
    let failures = 0;
    if (early) failures += 1;
    if (stopCalls !== 1) failures += 1;
    if (nativeCloseCalls !== 1) failures += 1;
    if (firstOutcome !== "close-failed") failures += 1;
    if (secondOutcome !== "close-failed") failures += 1;
    if (thirdOutcome !== "close-failed") failures += 1;
    return failures;
  }

  /** {@link Early} */
  static async earlyAdopt(): Promise<number> {
    let early: LineEvents | undefined;
    const line: Line = { send: () => undefined, close: () => undefined };
    const dialer = new PrimedDialer({
      dial: (_socket, _url, _headers, events) => {
        early = events;
        return line;
      },
    });
    dialer.prime("wss://example.test", { "Convex-Client": "test" });
    if (early === undefined) return 1;
    const events = early;
    events.open();
    const log: string[] = [];
    let settledTrailing = false;
    dialer.dial(
      1,
      "wss://example.test",
      { "Convex-Client": "test" },
      {
        open: () => {
          log.push("open");
          events.gone("dropped-during-open", 1006);
          void events.message("after-gone").then(() => {
            settledTrailing = true;
          });
        },
        message: async (text) => {
          log.push(`msg:${text}`);
        },
        gone: (reason, code) => {
          log.push(`gone:${reason}:${code}`);
        },
      },
    );
    const sync = log.join(",");
    await Promise.resolve();
    await Promise.resolve();
    let failures = 0;
    if (sync !== "open,gone:dropped-during-open:1006") failures += 1;
    if (log.join(",") !== "open,gone:dropped-during-open:1006") failures += 1;
    if (!settledTrailing) failures += 1;
    return failures;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 100;
    const small = await IngressCost.run(n);
    const large = await IngressCost.run(10 * n);
    const gates = [
      ["H3", "buffers", "input buffer bytes", small.bytes, large.bytes, Infinity],
      ["H10", "moves", "text moves", small.moves, large.moves, 0],
    ] as const;
    const lines = gates.map(([item, name, unit, at, atM, most]) => {
      const pass = at <= most && atM <= most && atM <= 2 * Math.max(at, 1);
      return `gate ${JSON.stringify({ item, gate: `ingress ${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: Number.isFinite(most) ? `<= ${most}` : "<= 2x", pass })}`;
    });
    const sessionFailures = await IngressCost.sessionClose();
    lines.push(
      `gate ${JSON.stringify({ item: "L4", gate: "ingress session close: fenced", unit: "failures", n: 1, m: 1, at: sessionFailures, atM: sessionFailures, bound: "= 0", pass: sessionFailures === 0 })}`,
    );
    const handleFailures = await IngressCost.handleClose();
    lines.push(
      `gate ${JSON.stringify({ item: "L4", gate: "ingress handle close: fenced", unit: "failures", n: 1, m: 1, at: handleFailures, atM: handleFailures, bound: "= 0", pass: handleFailures === 0 })}`,
    );
    const earlyFailures = await IngressCost.earlyAdopt();
    lines.push(
      `gate ${JSON.stringify({ item: "L4", gate: "ingress early adopt: synchronous gone", unit: "failures", n: 1, m: 1, at: earlyFailures, atM: earlyFailures, bound: "= 0", pass: earlyFailures === 0 })}`,
    );
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}
