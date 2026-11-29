import type { StoreRefused } from "../../../../docs/spec/queries/watches.yaml";
import type { Complete } from "../../../../docs/spec/queries/pagination.yaml";
import type { Tail } from "../../../../docs/spec/fields/feeds.yaml";
import type { Applied, Known, Owed, Untaken, Watch } from "../../../../docs/spec/sync/pages.yaml";

/**
 * What a `rows` read's run found, in the order the deployment's facts decide ({@link Watch},
 * {@link Owed}, {@link Known}): its tiling held other than one read piece, its run was refused,
 * the read carried an owed count, its run ended past another row than the span's end, it carries
 * nothing the read does not name, it carries rows with its part standing, or its part moved.
 */
export type Read<R = undefined, A = undefined> =
  | { readonly kind: "pieces" | "owed" | "moved" | "same" }
  | { readonly kind: "refused"; readonly refused: R }
  | { readonly kind: "rows" | "whole"; readonly rows: A };

/** A rows answer's part: standing, or carried whole. */
export type Part = "stands" | "whole";

/** What the deployment answers a page's watch ({@link Watch}): the refusal and the rows it
 * carries ride with it. */
export type Answer<R = undefined, A = undefined> =
  | { readonly kind: "split" | "holds" }
  | { readonly kind: "refused"; readonly refused: R }
  | { readonly kind: "rows"; readonly part: Part; readonly rows: A };

/**
 * How a page's watch stands to the page when its latest answer is seen, in the order the device
 * decides ({@link Watch}, {@link Applied}): another span, part, owed count or bound; other rows
 * through the open or an answer it took; no answer it has not taken; an answer before the newest
 * push the results reach; the open naming the page; other rows; the page's rows.
 */
export type Seen = "off" | "drifted" | "taken" | "fenced" | "opened" | "drifts" | "names";

/** Whether the watch an answer was fetched through names the page's rows. */
export type Rel = "drifts" | "names";

/**
 * What a fetched answer names against the page, in the order the device compares
 * ({@link StoreRefused}, {@link Owed}, {@link Watch}): the rows and part the store refused, other
 * rows the store having refused the page, what the page holds (a refusal it holds owed), or
 * anything else.
 */
export type Names = "refused" | "refusing" | "held" | "other";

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

/** How a taken answer finds its page: its part kept standing, or asked, replaced. */
export type Kept = "standing" | "asked";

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
        | "refusing";
    };

/** A step: the state it leads to and its effects, in order. */
export interface Stepped {
  readonly state: State;
  readonly effects: readonly Effect[];
}

type Bare = Exclude<Effect["kind"], "answer" | "take">;

const at = (kind: Exclude<State["kind"], "fetched">): State => ({ kind });

/**
 * A page's answer, from the moment the deployment builds it until the device has taken it up,
 * held it, or read the page again: one state union and one total step, the deployment's port of
 * `lean/Embedded/Pages.lean` (the device's is `crates/remote/src/driver/pages.rs`), held to it by
 * `node packages/embedded/bench/run.ts --race trace --domain pages`. The deployment builds a
 * `rows` read's answer ({@link Watch}, {@link Owed}, {@link Known}); the device's sight of it, its
 * take-up and the store's landing ({@link Applied}, {@link StoreRefused}, {@link Untaken},
 * {@link Complete}, {@link Tail}) are the model's, held here so the trace replays the whole machine.
 * A caller performs what a step returns and decides nothing it decided. An event a state does not
 * take changes nothing and does nothing.
 */
export class Pages {
  constructor(readonly state: State) {}

  /** What the deployment answers a watch whose read found `read`. */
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

  /** {@link StoreRefused}: a first refusal clears the page and reads it again, a later one holds
   * the refused rows. */
  #refused(event: Event): Stepped {
    switch (event.kind) {
      case "discard":
        return Pages.#to(at("rerun"), "discard");
      case "refuse":
        return Pages.#to(at("watched"), "refusing");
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

  /** {@link Watch}, {@link Owed}, {@link StoreRefused}: a split reads the page again; an answer
   * that changes nothing the page holds is held, through a watch naming other rows only when it
   * carries the rows; a refused page's answer naming its refused rows stands, any other reads it
   * again. */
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
          case "refusing":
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
          case "refusing":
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
        return "standing";
      case "whole":
        return "asked";
      default:
        return Pages.#never(part);
    }
  }

  /** The page holds the answer: watched again when its watch names other rows. */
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
