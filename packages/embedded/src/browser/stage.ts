import { convexToJson, jsonToConvex, type JSONValue, type Value } from "convex/values";

import { record } from "../lib/record";

/** One unanswered mutation of a page's client as the outbox's first stage holds it. */
export interface Staged {
  readonly mutationId: string;
  readonly path: string;
  readonly args: Record<string, unknown>;
  readonly landed?: number;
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
 * The outbox's first stage in a browser: every unanswered mutation of each page's client of one
 * store, one frame a call in the origin's localStorage, written in the call's own task and
 * removed once its page settles it, so the browser's storage process holds it from its call
 * whatever ends the page.
 */
export class Stage {
  private constructor(
    private readonly area: Area,
    private readonly prefix: string,
  ) {}

  static open(scope: string): Stage | undefined {
    try {
      return typeof localStorage === "undefined"
        ? undefined
        : new Stage(localStorage, `${scope}:outbox:`);
    } catch {
      return undefined;
    }
  }

  write(staged: Staged): void {
    const frame: Record<string, JSONValue> = {
      staged: staged.mutationId,
      path: staged.path,
      args: convexToJson(staged.args as Value),
    };
    if (staged.landed !== undefined) frame.landed = staged.landed;
    this.area.setItem(this.prefix + staged.mutationId, JSON.stringify(frame));
  }

  remove(mutationId: string): void {
    this.area.removeItem(this.prefix + mutationId);
  }

  /** The clients whose frames the stage holds. */
  clients(): Set<string> {
    const clients = new Set<string>();
    for (const key of this.keys()) {
      const client = Stage.client(key.slice(this.prefix.length));
      if (client !== undefined) clients.add(client);
    }
    return clients;
  }

  /** `client`'s frames in the order its page called them. */
  read(client: string): Staged[] {
    const read: { n: number; staged: Staged }[] = [];
    for (const key of this.keys()) {
      const mutationId = key.slice(this.prefix.length);
      if (Stage.client(mutationId) !== client) continue;
      const staged = Stage.frame(mutationId, this.area.getItem(key));
      if (staged !== undefined)
        read.push({ n: Number(mutationId.slice(client.length + 1)), staged });
    }
    return read.sort((left, right) => left.n - right.n).map(({ staged }) => staged);
  }

  private keys(): string[] {
    const keys: string[] = [];
    for (let at = 0; at < this.area.length; at += 1) {
      const key = this.area.key(at);
      if (key?.startsWith(this.prefix) === true) keys.push(key);
    }
    return keys;
  }

  private static client(mutationId: string): string | undefined {
    const at = mutationId.lastIndexOf(":");
    return at > 0 ? mutationId.slice(0, at) : undefined;
  }

  private static frame(mutationId: string, text: string | null): Staged | undefined {
    if (text === null) return undefined;
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      return undefined;
    }
    const frame = record(parsed);
    if (frame?.staged !== mutationId || typeof frame.path !== "string") return undefined;
    const args = record(jsonToConvex(frame.args as JSONValue));
    if (args === undefined) return undefined;
    return {
      mutationId,
      path: frame.path,
      args,
      ...(typeof frame.landed === "number" ? { landed: frame.landed } : {}),
    };
  }
}
