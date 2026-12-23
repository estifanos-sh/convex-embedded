import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import { makeFunctionReference } from "convex/server";

declare global {
  /** The tab the `browser` row drives (`bench/runner/typists.ts`). */
  var typist: Typist;
  /** Each report of the tab, handed to the row. */
  function typistTold(report: Told): Promise<void>;
  /** A token the row mints anew for the session the tab signs in to. */
  function typistToken(forced: boolean): Promise<string>;
}

/** What a tab reports to the row. */
export type Told =
  | { readonly kind: "opened" }
  | { readonly kind: "failed"; readonly error: string }
  | { readonly kind: "state"; readonly inflight: number; readonly connected: boolean }
  | { readonly kind: "answer"; readonly text: string | null }
  | { readonly kind: "unanswered" }
  | { readonly kind: "refused"; readonly error: string }
  | { readonly kind: "invoked"; readonly text: string }
  | { readonly kind: "staged"; readonly text: string }
  | { readonly kind: "linked"; readonly runner: string }
  | { readonly kind: "reported"; readonly report: string; readonly on: boolean }
  | { readonly kind: "stored"; readonly value: string }
  | { readonly kind: "signed"; readonly authenticated: boolean };

/** A refusal as the row reads it: its code (`error.data.code`, as an application reads a
 * `ConvexError`'s), or `untyped`, its name and message. */
function described(error: unknown): string {
  const { data, name, message } = Object(error);
  const { code } = Object(data);
  return `${typeof code === "string" ? code : "untyped"} ${String(name)}: ${String(message)}`;
}

/**
 * Reports each keystroke's stage frame once the origin's localStorage took it
 * (docs/spec/storage/stage.yaml, Staged): the write itself is the witness, so no frame is looked
 * for. A failed write throws as it did, reporting nothing, and a report's own failure never
 * reaches the stage, which reads any throw of `setItem` as the origin's quota.
 */
function witnessed(): void {
  // The page's only Storage is the origin's localStorage, the stage's area.
  const write = Storage.prototype.setItem.bind(localStorage);
  Storage.prototype.setItem = (key: string, value: string): void => {
    write(key, value);
    typistTold({ kind: "stored", value }).catch(() => undefined);
    if (!key.includes(":stage:1:") || key.includes(":stage:1:identity:")) return;
    try {
      const { path, args } = Object(JSON.parse(value));
      const { text } = Object(args);
      if (path === "notes:type" && typeof text === "string")
        typistTold({ kind: "staged", text }).catch(() => undefined);
    } catch {
      // A frame this page cannot read stages no keystroke of the row's.
    }
  };
}

/**
 * Reports each link the client opens to its store's leader (its `init`) and each `report` it asks
 * over one, in the order posted (docs/spec/runtime/client.yaml, Reports): a following tab's link is
 * a `MessagePort`, a leading tab's its store's `Worker`, and only the current link is posted to.
 */
function asked(): void {
  const told = (message: unknown): void => {
    const { op, path, args, runnerId } = Object(message);
    if (op === "init" && typeof runnerId === "string")
      typistTold({ kind: "linked", runner: runnerId }).catch(() => undefined);
    else if (op === "call" && path === "report" && Array.isArray(args))
      typistTold({ kind: "reported", report: String(args[0]), on: args[1] === true }).catch(
        () => undefined,
      );
  };
  const posting: ProxyHandler<MessagePort["postMessage"] & Worker["postMessage"]> = {
    apply: (post, self, posted: unknown[]) => {
      told(posted[0]);
      return Reflect.apply(post, self, posted);
    },
  };
  // oxlint-disable-next-line typescript/unbound-method -- applied to the port it is called on
  MessagePort.prototype.postMessage = new Proxy(MessagePort.prototype.postMessage, posting);
  // oxlint-disable-next-line typescript/unbound-method -- applied to the worker it is called on
  Worker.prototype.postMessage = new Proxy(Worker.prototype.postMessage, posting);
}

const TYPE = makeFunctionReference<"mutation", { id: string; text: string }, null>("notes:type");
const SEAT = makeFunctionReference<
  "mutation",
  { vault: string; seats: number; count: number; pay: { owner: string; salary: number } },
  string
>("vaults:seat");
const ADD = makeFunctionReference<"mutation", { run: string; n: number }, string>("owned:add");
const CALLED = makeFunctionReference<"query", Record<string, never>, unknown>("vaults:called");
const TEXT = makeFunctionReference<"query", { id: string }, string | null>("notes:text");

/**
 * One tab of a browser device: the bench's application through the package's browser client, as
 * an application's page holds it. Every tab of a device shares its origin's one store, led by one
 * tab's worker and followed by the others' (docs/spec/runtime/tabs.yaml, Leader).
 */
export class Typist {
  private readonly client: ConvexEmbeddedClient;

  constructor(url: string) {
    this.client = new ConvexEmbeddedClient(url);
    const state = (): void => {
      const { inflightMutations, isWebSocketConnected } = this.client.connectionState();
      void typistTold({
        kind: "state",
        inflight: inflightMutations,
        connected: isWebSocketConnected,
      });
    };
    this.client.subscribeToConnectionState(state);
    this.client.open().then(
      () => {
        void typistTold({ kind: "opened" });
        state();
      },
      (error: unknown) => void typistTold({ kind: "failed", error: described(error) }),
    );
  }

  /**
   * One keystroke, `text` typed at the end of note `id`: resolves once the mutation does. The row
   * is told the call was invoked before the client takes it; its stage frame is reported as it is
   * written ({@link witnessed}).
   */
  async type(id: string, text: string): Promise<string> {
    void typistTold({ kind: "invoked", text });
    return await this.client.mutation(TYPE, { id, text }).then(
      () => "resolved",
      (error: unknown) => `refused ${described(error)}`,
    );
  }

  /** Holds a listener of the client's peers report for the rest of the tab's life. */
  report(): void {
    this.client.subscribeToPeers(() => undefined);
  }

  /** Signs the tab in to the row's session, or out; the row hears once the session is accepted. */
  sign(signed: boolean): void {
    if (!signed) this.client.clearAuth();
    else
      this.client.setAuth(
        ({ forceRefreshToken }) => typistToken(forceRefreshToken),
        (authenticated) => void typistTold({ kind: "signed", authenticated }),
      );
  }

  /** The subject `getAuth` answers, `undefined` while it answers none. */
  named(): unknown {
    return this.client.getAuth()?.decoded.sub;
  }

  /** Pays `vault` a sealed pay whose owner is `owner`: how the call ended. */
  async pay(vault: string, owner: string): Promise<string> {
    return await this.client
      .mutation(SEAT, { vault, seats: 0, count: 0, pay: { owner, salary: 1 } })
      .then(
        () => "resolved",
        (error: unknown) => `refused ${described(error)}`,
      );
  }

  /** Adds the account's row of `run`: how the call ended. */
  async add(run: string): Promise<string> {
    return await this.client.mutation(ADD, { run, n: 0 }).then(
      () => "resolved",
      (error: unknown) => `refused ${described(error)}`,
    );
  }

  /** The device's call revisions, as JSON (docs/spec/mutations/revisions.yaml, Called). */
  async revised(): Promise<string> {
    return JSON.stringify(await this.client.query(CALLED, {}));
  }

  /** Hands each answer of note `id`'s text to the row. */
  watch(id: string): void {
    const watch = this.client.watchQuery(TEXT, { id });
    const answer = (): void => {
      let text: string | null | undefined;
      try {
        text = watch.localQueryResult();
      } catch (error) {
        void typistTold({ kind: "refused", error: described(error) });
        return;
      }
      void typistTold(text === undefined ? { kind: "unanswered" } : { kind: "answer", text });
    };
    watch.onUpdate(answer);
    answer();
  }
}

witnessed();
asked();
globalThis.typist = new Typist(new URLSearchParams(location.search).get("open") ?? "");
