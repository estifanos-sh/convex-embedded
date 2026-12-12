import type { StoreRefused } from "../../../../docs/spec/queries/watches.yaml";
import type { Complete } from "../../../../docs/spec/queries/pagination.yaml";
import type { Tail } from "../../../../docs/spec/fields/feeds.yaml";
import type { Applied, Known, Owed, Untaken, Watch } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Watch}, {@link Owed}, {@link Known} */
export type Read<R = undefined, A = undefined> =
  | { readonly kind: "pieces" | "owed" | "moved" | "same" }
  | { readonly kind: "refused"; readonly refused: R }
  | { readonly kind: "rows" | "whole"; readonly rows: A };

export type Part = "stands" | "whole";

/** {@link Watch} */
export type Answer<R = undefined, A = undefined> =
  | { readonly kind: "split" | "holds" }
  | { readonly kind: "refused"; readonly refused: R }
  | { readonly kind: "rows"; readonly part: Part; readonly rows: A };

/** {@link Watch}, {@link Applied} */
export type Seen = "off" | "drifted" | "taken" | "fenced" | "opened" | "drifts" | "names";

export type Rel = "drifts" | "names";

/** {@link StoreRefused}, {@link Owed}, {@link Watch} */
export type Names = "refused" | "refusal" | "held" | "other";

export type Event =
  | { readonly kind: "read"; readonly read: Read }
  | { readonly kind: "see"; readonly seen: Seen }
  | { readonly kind: "take"; readonly answer: Answer; readonly names: Names }
  | {
      readonly kind:
        | "desync"
        | "reach"
        | "watch"
        | "lands"
        | "ran"
        | "land"
        | "untake"
        | "discard"
        | "refuse";
    };

export type State =
  | {
      readonly kind:
        | "watched"
        | "answered"
        | "fenced"
        | "rewatch"
        | "reopened"
        | "rerun"
        | "desynced"
        | "staged";
    }
  | { readonly kind: "fetched"; readonly rel: Rel };

export type Kept = "stood" | "asked";

export type Effect =
  | { readonly kind: "answer"; readonly answer: Answer }
  | { readonly kind: "take"; readonly kept: Kept }
  | {
      readonly kind:
        | "rewatch"
        | "fence"
        | "reopen"
        | "unrefuse"
        | "unfollow"
        | "took"
        | "lapse"
        | "rerun"
        | "desync"
        | "held"
        | "stands"
        | "report"
        | "drift"
        | "settle"
        | "watch"
        | "stage"
        | "stood"
        | "rehold"
        | "discard"
        | "refusal";
    };

export interface Stepped {
  readonly state: State;
  readonly effects: readonly Effect[];
}

type Bare = Exclude<Effect["kind"], "answer" | "take">;

const at = (kind: Exclude<State["kind"], "fetched">): State => ({ kind });

/** {@link Watch}, {@link Owed}, {@link Known}, {@link Applied}, {@link StoreRefused}, {@link Untaken}, {@link Complete}, {@link Tail} */
export class Pages {
  constructor(readonly state: State) {}

  static answer<R, A>(this: void, read: Read<R, A>): Answer<R, A> {
    switch (read.kind) {
      case "pieces":
      case "owed":
      case "moved":
        return { kind: "split" };
      case "refused":
        return { kind: "refused", refused: read.refused };
      case "same":
        return { kind: "holds" };
      case "rows":
        return { kind: "rows", part: "stands", rows: read.rows };
      case "whole":
        return { kind: "rows", part: "whole", rows: read.rows };
      default:
        return Pages.#never(read);
    }
  }

  step(event: Event): Stepped {
    const { state } = this;
    switch (state.kind) {
      case "watched":
        switch (event.kind) {
          case "read":
            return {
              state: at("answered"),
              effects: [{ kind: "answer", answer: Pages.answer(event.read) }],
            };
          default:
            return this.#same();
        }
      case "answered":
        switch (event.kind) {
          case "see":
            return Pages.#seen(event.seen);
          default:
            return this.#same();
        }
      case "fetched":
        switch (event.kind) {
          case "take":
            return Pages.#taken(state.rel, event.answer, event.names);
          case "desync":
            return Pages.#desynced(state.rel);
          default:
            return this.#same();
        }
      case "fenced":
        switch (event.kind) {
          case "reach":
            return { state: at("answered"), effects: [] };
          default:
            return this.#same();
        }
      case "rewatch":
        switch (event.kind) {
          case "watch":
            return Pages.#to(at("watched"), "watch");
          default:
            return this.#same();
        }
      case "reopened":
        switch (event.kind) {
          case "watch":
            return Pages.#to(at("watched"), "watch");
          case "lands":
            return Pages.#to(at("staged"), "stage");
          default:
            return this.#same();
        }
      case "rerun":
        switch (event.kind) {
          case "ran":
            return Pages.#to(at("staged"), "stage");
          default:
            return this.#same();
        }
      case "staged":
        switch (event.kind) {
          case "land":
            return Pages.#to(at("watched"), "stood");
          case "untake":
            return Pages.#to(at("rerun"), "rehold", "lapse", "rerun");
          default:
            return this.#refused(event);
        }
      case "desynced":
        return this.#refused(event);
      default:
        return Pages.#never(state);
    }
  }

  #same(): Stepped {
    return { state: this.state, effects: [] };
  }

  /** {@link StoreRefused} */
  #refused(event: Event): Stepped {
    switch (event.kind) {
      case "discard":
        return Pages.#to(at("rerun"), "discard");
      case "refuse":
        return Pages.#to(at("watched"), "refusal");
      default:
        return this.#same();
    }
  }

  /** {@link Watch}, {@link Applied} */
  static #seen(this: void, seen: Seen): Stepped {
    switch (seen) {
      case "off":
      case "drifted":
        return Pages.#to(at("rewatch"), "rewatch");
      case "taken":
        return { state: at("watched"), effects: [] };
      case "fenced":
        return Pages.#to(at("fenced"), "fence");
      case "opened":
        return Pages.#to(at("reopened"), "reopen");
      case "drifts":
      case "names":
        return { state: { kind: "fetched", rel: seen }, effects: [] };
      default:
        return Pages.#never(seen);
    }
  }

  static #desynced(this: void, rel: Rel): Stepped {
    switch (rel) {
      case "drifts":
        return Pages.#to(at("rewatch"), "rewatch");
      case "names":
        return Pages.#to(at("desynced"), "unfollow", "took", "lapse", "desync");
      default:
        return Pages.#never(rel);
    }
  }

  /** {@link Watch}, {@link Owed}, {@link StoreRefused} */
  static #taken(this: void, rel: Rel, answer: Answer, names: Names): Stepped {
    switch (answer.kind) {
      case "split":
        return Pages.#to(at("rerun"), "unfollow", "took", "lapse", "rerun");
      case "holds":
        switch (rel) {
          case "drifts":
            return Pages.#to(at("rewatch"), "rewatch");
          case "names":
            return Pages.#to(at("watched"), "unrefuse", "held", "settle");
          default:
            return Pages.#never(rel);
        }
      case "refused":
        switch (names) {
          case "held":
            return Pages.#held(rel, "unrefuse", "report", "held");
          case "refused":
          case "refusal":
          case "other":
            return {
              state: at("staged"),
              effects: [{ kind: "unrefuse" }, { kind: "take", kept: "asked" }],
            };
          default:
            return Pages.#never(names);
        }
      case "rows":
        switch (names) {
          case "refused":
            return Pages.#to(at("watched"), "took", "stands", "settle");
          case "refusal":
            return Pages.#to(at("rerun"), "unrefuse", "unfollow", "lapse", "rerun", "settle");
          case "held":
            return Pages.#held(rel, "held");
          case "other":
            return {
              state: at("staged"),
              effects: [{ kind: "take", kept: Pages.#kept(answer.part) }],
            };
          default:
            return Pages.#never(names);
        }
      default:
        return Pages.#never(answer);
    }
  }

  static #kept(this: void, part: Part): Kept {
    switch (part) {
      case "stands":
        return "stood";
      case "whole":
        return "asked";
      default:
        return Pages.#never(part);
    }
  }

  static #held(this: void, rel: Rel, ...first: Bare[]): Stepped {
    switch (rel) {
      case "drifts":
        return Pages.#to(at("watched"), ...first, "drift", "settle");
      case "names":
        return Pages.#to(at("watched"), ...first, "settle");
      default:
        return Pages.#never(rel);
    }
  }

  static #to(this: void, state: State, ...kinds: Bare[]): Stepped {
    return { state, effects: kinds.map((kind) => ({ kind })) };
  }

  static #never(this: void, value: never): never {
    return value;
  }
}
