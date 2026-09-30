import { record } from "../lib/record";

/**
 * The hosted calls the actor has in flight on the socket: each mutation until its response, and
 * each one-shot query (a page read or a history read) until the actor removes it. The replica's
 * inbox subscription stays for the life of the connection and is never a call. A socket that
 * goes away takes every call with it; the actor sends again what it still wants.
 */
export class Calls {
  readonly #mutations = new Map<number, number>();
  readonly #queries = new Map<number, number>();

  /** A frame the actor sent, whose call its operation deadline ends by `due`. */
  sent(message: string, due: number): void {
    if (message.startsWith('{"type":"Mutation"')) {
      const id = /^\{"type":"Mutation","requestId":(\d+)/.exec(message)?.[1];
      if (id !== undefined) this.#mutations.set(Number(id), due);
      return;
    }
    if (!message.startsWith('{"type":"ModifyQuerySet"')) return;
    let parsed: unknown;
    try {
      parsed = JSON.parse(message);
    } catch {
      return;
    }
    const modifications = record(parsed)?.modifications;
    if (!Array.isArray(modifications)) return;
    for (const modification of modifications) {
      const fields = record(modification);
      const id = fields?.queryId;
      if (typeof id !== "number") continue;
      if (fields?.type === "Remove") this.#queries.delete(id);
      else if (fields?.type === "Add" && !Calls.#subscription(fields.args)) {
        this.#queries.set(id, due);
      }
    }
  }

  /** A frame the deployment sent: a mutation's response ends its call. */
  received(message: string): void {
    if (this.#mutations.size === 0 || !message.includes('"MutationResponse"')) return;
    let parsed: unknown;
    try {
      parsed = JSON.parse(message);
    } catch {
      return;
    }
    const fields = record(parsed);
    if (fields?.type === "MutationResponse" && typeof fields.requestId === "number") {
      this.#mutations.delete(fields.requestId);
    }
  }

  reset(): void {
    this.#mutations.clear();
    this.#queries.clear();
  }

  /** The earliest deadline among the calls in flight, or `undefined` with none. */
  get due(): number | undefined {
    let due: number | undefined;
    for (const at of [...this.#mutations.values(), ...this.#queries.values()]) {
      due = due === undefined ? at : Math.min(due, at);
    }
    return due;
  }

  /** Whether a query's arguments are the replica's inbox, held for the connection's life. */
  static #subscription(args: unknown): boolean {
    const [first] = Array.isArray(args) ? args : [];
    return record(record(first)?.request)?.kind === "inbox";
  }
}
