import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import type { ConnectionState } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { jsonToConvex, type Value } from "convex/values";

import { SignIn } from "../../../../demos/notes/lib/signin";
import type { EmbeddedConnectionState } from "../../src/client/connection";
import { handle } from "../../src/client/handle";
import { Session, type SessionState } from "../../src/peer/session";
import type { Closing } from "../../../../docs/spec/sync/pages.yaml";
import type { Leader } from "../../../../docs/spec/runtime/tabs.yaml";

declare global {
  /** The tab's client, which a product check's device process drives (`bench/tabs/replica.ts`). */
  var tab: Driver;
  /** Each answer a watch of the tab gave, handed to the device process. */
  function tabAnswered(watch: number, answer: unknown): Promise<void>;
  /** A watch's answer that was a refusal. */
  function tabRefused(watch: number, error: string): Promise<void>;
  /** Each connection state the tab's client published. */
  function tabState(state: EmbeddedConnectionState): Promise<void>;
  /** Each `ConnectionState` the tab's client handed `subscribeToConnectionState`. */
  function tabConvex(state: ConnectionState): Promise<void>;
  /** The open `?open=` started as the page loaded: its refusal, or `undefined` once open. */
  var opening: Promise<string | undefined> | undefined;
  /** The bench page's session of its store, which the `shared` check drives. */
  var sharing: Sharing;
  /** Each state the tab's session moved to. */
  function tabShared(state: SessionState): Promise<void>;
}

/** What the `shared` check calls on a bench page's tab: one session of its store. */
export interface Sharing {
  share(): Promise<void>;
  unshare(): Promise<void>;
}

/** What a device process calls on a tab, whichever application the tab loads. */
export interface Driver {
  open(url: string | null): Promise<void>;
  connection(): ConnectionState;
  mutation(name: string, args: string): Promise<unknown>;
  query(name: string, args: string): Promise<unknown>;
  watch(id: number, name: string, args: string): void;
  signIn(name: string): Promise<boolean>;
  signOut(): void;
  unwatch(id: number): void;
  close(): Promise<void>;
}

/**
 * One tab of a browser device: the bench's application through the package's browser client, as
 * an application's page holds it. Every tab of a device shares its origin's one store, led by one
 * tab's worker and followed by the others' ({@link Leader}).
 */
export class Tab implements Driver, Sharing {
  private client: ConvexEmbeddedClient | undefined;
  private session: Session | undefined;
  private readonly watches = new Map<number, () => void>();

  /** Opens the client, replicating with the deployment at `url` when one is given. */
  async open(url: string | null): Promise<void> {
    const client = new ConvexEmbeddedClient(url ?? undefined);
    client[handle].connection.subscribe((state) => void tabState(state));
    void tabState(client[handle].connection.get());
    client.subscribeToConnectionState((state) => void tabConvex(state));
    void tabConvex(client.connectionState());
    this.client = client;
    const opening = client.open();
    for (let pass = 0; pass < 6 && rows > 0; pass += 1) setTimeout(() => render(rows), 0);
    await opening;
  }

  /** What the client's `connectionState()` answers now. */
  connection(): ConnectionState {
    return this.opened().connectionState();
  }

  mutation(name: string, args: string): Promise<unknown> {
    return this.opened().mutation(makeFunctionReference<"mutation">(name), decodeArgs(args));
  }

  query(name: string, args: string): Promise<unknown> {
    return this.opened().query(makeFunctionReference<"query">(name), decodeArgs(args));
  }

  /** Hands each answer of `name` to the device process under `id` until `unwatch(id)`. */
  watch(id: number, name: string, args: string): void {
    const watch = this.opened().watchQuery(makeFunctionReference<"query">(name), decodeArgs(args));
    const answer = () => {
      let value: unknown;
      try {
        value = watch.localQueryResult();
      } catch (error) {
        void tabRefused(id, String(error).slice(0, 300));
        return;
      }
      if (value !== undefined) void tabAnswered(id, value);
    };
    this.watches.set(id, watch.onUpdate(answer));
    answer();
  }

  /** Signs in as `name`, as an application's `setAuth`; resolves with its `onChange`. */
  signIn(name: string): Promise<boolean> {
    const signIn = new SignIn(name);
    return new Promise((changed) =>
      this.opened().setAuth(
        async () => await signIn.token(performance.timeOrigin + performance.now()),
        changed,
      ),
    );
  }

  /** Signs out, as an application's `clearAuth`. */
  signOut(): void {
    this.opened().clearAuth();
  }

  unwatch(id: number): void {
    this.watches.get(id)?.();
    this.watches.delete(id);
  }

  /** Opens a session of the tab's store, each state it moves to handed to the device process. */
  async share(): Promise<void> {
    const session = await Session.open(this.opened());
    this.session = session;
    session.subscribeToState((state) => void tabShared(state));
    void tabShared(session.state());
  }

  /** Closes the tab's session. */
  async unshare(): Promise<void> {
    await this.session?.close();
    this.session = undefined;
  }

  /** Closes the client as a page's unload does, its watches held ({@link Closing}). */
  async close(): Promise<void> {
    await this.session?.close();
    this.session = undefined;
    await this.client?.close();
    this.client = undefined;
    this.watches.clear();
  }

  private opened(): ConvexEmbeddedClient {
    if (this.client === undefined) throw new Error("the tab's client is not open");
    return this.client;
  }
}

/** A function's arguments from Convex's JSON encoding, as the device process sends them. */
function decodeArgs(text: string): Record<string, Value> {
  const value = jsonToConvex(JSON.parse(text));
  if (
    typeof value !== "object" ||
    value === null ||
    Array.isArray(value) ||
    value instanceof ArrayBuffer
  )
    throw new Error("a function's arguments are an object");
  return Object.fromEntries(
    Object.entries(value).filter((entry): entry is [string, Value] => entry[1] !== undefined),
  );
}

/**
 * The rows `?render=N` names, rendered in a few passes while the client opens, as an application
 * renders what it holds: the page's main thread is busy while its worker opens the store.
 */
function render(rows: number): void {
  const list = document.createElement("ul");
  for (let n = 0; n < rows; n += 1) {
    const item = document.createElement("li");
    item.textContent = `${n}: ${"x".repeat(64)}`;
    list.append(item);
  }
  document.body.replaceChildren(list);
}

/** A refusal as the device process reads it: its code, or `untyped`, its name and message. */
function described(error: unknown): string {
  const { code, name, message } = Object(error);
  return `${typeof code === "string" ? code : "untyped"} ${String(name)}: ${String(message)}`;
}

const search = new URLSearchParams(location.search);
const rows = Number(search.get("render") ?? 0);

const driven = new Tab();
globalThis.tab = driven;
globalThis.sharing = driven;
// An application's page opens its client as it loads, so its worker starts while the page that
// unloaded may still be ending its own.
const opens = search.get("open");
if (opens !== null)
  globalThis.opening = globalThis.tab.open(opens).then(() => undefined, described);
