import { convexToJson, jsonToConvex, type JSONValue, type Value } from "convex/values";

import { EmbeddedError, EmbeddedInadmissibleError } from "../lib/error";
import { record } from "../lib/record";
import type { Quota, Staged as StagedRule } from "../../../../docs/spec/storage/stage.yaml";

/**
 * Whom a frame's call runs as, written before any frame of its epoch: the issuer and subject of the
 * token its page handed (unverified, as the core reads a token to start offline), signed out once
 * the page cleared its source or for a token that is no such JWT, or the store's own identity, by
 * its partition key, before it set any.
 */
export type Stamp = { out: true } | { iss: string; sub: string } | { store: string };

/** One unanswered mutation of a page's client as the stage holds it. */
export interface Staged {
  readonly mutationId: string;
  readonly path: string;
  readonly args: Record<string, unknown>;
  /** The page's count of `identity.set` calls before it, which names the frame's stamp. */
  readonly epoch: number;
}

/** What one client's page left: its frames in call order, and its stamps by epoch. */
export interface Left {
  readonly frames: Staged[];
  readonly stamps: Map<number, Stamp>;
}

/** What one scan of the stage read: each client's frames, and the keys it could not decode. */
export interface Scan {
  readonly clients: Map<string, Left>;
  readonly damaged: string[];
}

interface Area {
  readonly length: number;
  getItem(key: string): string | null;
  key(index: number): string | null;
  removeItem(key: string): void;
  setItem(key: string, value: string): void;
}

declare const localStorage: Area | undefined;

/**
 * Every unanswered mutation of each page's client of one store, one frame a call in the origin's
 * localStorage, written in the call's own task and removed once its call is decided, so the
 * browser's storage process holds it from its call whatever ends the page ({@link StagedRule}).
 * Its keys carry their format's version: a later build reads each version, and an earlier one
 * passes over a key it does not know.
 */
export class Stage {
  static readonly VERSION = 1;

  private constructor(
    private readonly area: Area,
    private readonly prefix: string,
  ) {}

  /** The stage of the store `scope` names; a context without localStorage runs no client. */
  static open(scope: string): Stage {
    let area: Area | undefined;
    try {
      area = typeof localStorage === "undefined" ? undefined : localStorage;
    } catch {}
    if (area === undefined)
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "ConvexEmbeddedClient browser runtime requires localStorage.",
      );
    return new Stage(area, `${scope}:stage:${Stage.VERSION}:`);
  }

  /** Writes `staged`, or refuses it whole when the origin's quota cannot hold it. */
  write(staged: Staged): void {
    const frame = {
      path: staged.path,
      args: convexToJson(staged.args as Value),
      epoch: staged.epoch,
    };
    this.set(staged.mutationId, JSON.stringify(frame));
  }

  remove(mutationId: string): void {
    this.area.removeItem(this.prefix + mutationId);
  }

  /** Names whom `client`'s calls of `epoch` run as. */
  stamp(client: string, epoch: number, stamp: Stamp): void {
    this.set(`identity:${client}:${epoch}`, JSON.stringify(stamp));
  }

  /** Removes `client`'s stamps once none of its frames is left. */
  unstamp(client: string): void {
    const prefix = `${this.prefix}identity:${client}:`;
    for (const key of this.keys()) if (key.startsWith(prefix)) this.area.removeItem(key);
  }

  /** One pass over the origin's keys: every client's frames and stamps. */
  scan(): Scan {
    const clients = new Map<string, Left>();
    const damaged: string[] = [];
    const order = new Map<Staged, number>();
    const left = (client: string): Left => {
      const found = clients.get(client) ?? { frames: [], stamps: new Map() };
      clients.set(client, found);
      return found;
    };
    for (const key of this.keys()) {
      const name = key.slice(this.prefix.length);
      const at = name.lastIndexOf(":");
      const n = Number(name.slice(at + 1));
      if (at <= 0 || !Number.isSafeInteger(n)) {
        damaged.push(key);
        continue;
      }
      const text = this.area.getItem(key);
      if (name.startsWith("identity:")) {
        const stamp = Stage.stamped(text);
        if (stamp === undefined) damaged.push(key);
        else left(name.slice("identity:".length, at)).stamps.set(n, stamp);
        continue;
      }
      const staged = Stage.frame(name, text);
      if (staged === undefined) {
        damaged.push(key);
        continue;
      }
      order.set(staged, n);
      left(name.slice(0, at)).frames.push(staged);
    }
    for (const { frames } of clients.values())
      frames.sort((a, b) => (order.get(a) ?? 0) - (order.get(b) ?? 0));
    return { clients, damaged };
  }

  /** Removes a key `scan` could not decode, once reported. */
  drop(key: string): void {
    if (key.startsWith(this.prefix)) this.area.removeItem(key);
  }

  /**
   * The issuer and subject a token names, unverified: a JWT's payload as the core reads it to
   * start offline, never to enter a partition.
   */
  static bearer(token: string): Stamp | undefined {
    const payload = token.split(".")[1];
    if (payload === undefined) return undefined;
    let claims: Record<string, unknown> | undefined;
    try {
      const base64 = payload.replaceAll("-", "+").replaceAll("_", "/");
      claims = record(JSON.parse(atob(base64.padEnd(Math.ceil(base64.length / 4) * 4, "="))));
    } catch {
      return undefined;
    }
    return typeof claims?.iss === "string" && typeof claims.sub === "string"
      ? { iss: claims.iss, sub: claims.sub }
      : undefined;
  }

  /** Whether `a` and `b` name one identity. */
  static same(a: Stamp, b: Stamp): boolean {
    if ("out" in a) return "out" in b;
    if ("store" in a) return "store" in b && a.store === b.store;
    return "iss" in b && a.iss === b.iss && a.sub === b.sub;
  }

  /** {@link Quota} */
  private set(name: string, value: string): void {
    try {
      this.area.setItem(this.prefix + name, value);
    } catch (error) {
      throw new EmbeddedInadmissibleError("limitExceeded", {
        cause: error,
        message: `stageBytes: the origin's localStorage, which the application and its tabs share, cannot hold this call's ${(this.prefix.length + name.length + value.length) * 2} bytes beside what it holds`,
      });
    }
  }

  private keys(): string[] {
    const keys: string[] = [];
    for (let at = 0; at < this.area.length; at += 1) {
      const key = this.area.key(at);
      if (key?.startsWith(this.prefix) === true) keys.push(key);
    }
    return keys;
  }

  private static frame(mutationId: string, text: string | null): Staged | undefined {
    const frame = record(Stage.parsed(text));
    const epoch = frame?.epoch;
    if (
      typeof frame?.path !== "string" ||
      typeof epoch !== "number" ||
      !Number.isSafeInteger(epoch)
    )
      return undefined;
    let args: Record<string, unknown> | undefined;
    try {
      args = record(jsonToConvex(frame.args as JSONValue));
    } catch {
      return undefined;
    }
    return args === undefined ? undefined : { mutationId, path: frame.path, args, epoch };
  }

  private static stamped(text: string | null): Stamp | undefined {
    const stamp = record(Stage.parsed(text));
    if (stamp?.out === true) return { out: true };
    if (typeof stamp?.iss === "string" && typeof stamp.sub === "string")
      return { iss: stamp.iss, sub: stamp.sub };
    if (typeof stamp?.store === "string") return { store: stamp.store };
    return undefined;
  }

  private static parsed(text: string | null): unknown {
    if (text === null) return undefined;
    try {
      return JSON.parse(text);
    } catch {
      return undefined;
    }
  }
}
