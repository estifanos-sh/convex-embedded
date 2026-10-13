import { EmbeddedInvariantError } from "../../lib/error";
import type { Writer } from "../../sequence/id";
import { type Fix, Lanes, type Own } from "../../sequence/lanes";
import { type State, VIEW } from "../../sequence/state";
import { Versions } from "./versions";

/** `B` for a record of a kind other than text: the state, and the repairs it made. */
export interface Viewed {
  /** The seq it stands on: the record's base, or the oldest the field keeps when that is later. */
  readonly base: number;
  readonly state: State;
  readonly fixes: readonly Fix[];
  /** The oldest seq the record's placement reads the log from. */
  readonly needs: number;
  /** The writer's branch the pending records were folded on, and the oldest base it stands on. */
  readonly lanes?: { readonly lanes: Lanes; readonly from: number };
}

/**
 * `B` for a record of a kind other than text (protocol §4.2): canonical(base), and the writer's
 * records canonical(base) lacks (merged as authored and Head'ed as the deployment wrote them)
 * folded on top by the walker on the writer's branch, from the oldest base any of them, or any of
 * its entries past it, stands on. Those are its entries the log holds past the base, through the
 * writer's tail, which its device no longer names once the feed brought them, and then its
 * pending records no entry holds yet.
 * Every read is of immutable documents: the bases, and log pages that exist before the push.
 */
export class View {
  constructor(private readonly versions: Versions) {}

  /**
   * The seq a writer's branch loads from (§4.4's fixpoint): below `from` and below the base of
   * every one of the writer's entries the log holds past it through `through`, repeated over the
   * entries each lowering uncovers, but never below `kept`, the oldest seq the field still builds:
   * an entry standing below it stands, on the branch, on the state there. Nothing when the log no
   * longer holds the rows the fixpoint reads.
   */
  static async floor(
    versions: Versions,
    writer: Writer,
    from: number,
    through: number,
    kept: number,
  ): Promise<number | undefined> {
    let floor = Math.max(from, kept);
    let rows = await versions.held(floor, through);
    for (;;) {
      if (rows === undefined) return undefined;
      const low = floor;
      for (const row of rows)
        if (Versions.mine(row, writer)) floor = Math.max(kept, Math.min(floor, row.base));
      if (floor >= low) return floor + 1;
      rows = await versions.held(floor, low);
    }
  }

  /**
   * `B` at `base`, folding the writer's entries through its tail `tail` and then `pending`. A
   * base, or a pending record's, below the oldest state the field keeps (its device fell that far
   * behind) is read at that oldest state instead, as the deployment rebuilds there, so the
   * record's compile stands on what the field still holds.
   */
  async read(writer: Writer, base: number, tail: number, pending: readonly Own[]): Promise<Viewed> {
    const read = await this.#read(writer, base, tail, pending, Number.NEGATIVE_INFINITY);
    if (read !== undefined) return read;
    const kept = await this.versions.kept();
    const held =
      kept === undefined ? undefined : await this.#read(writer, base, tail, pending, kept);
    if (held === undefined) throw View.#below();
    return held;
  }

  async #read(
    writer: Writer,
    base: number,
    tail: number,
    pending: readonly Own[],
    kept: number,
  ): Promise<Viewed | undefined> {
    const versions = this.versions;
    const at = Math.max(base, kept);
    const past = tail > at ? await versions.held(at, tail) : [];
    if (past === undefined) return undefined;
    const owns: Own[] = [];
    for (const row of past)
      if (Versions.mine(row, writer)) {
        const own = Versions.placed(row).own;
        if (own !== undefined) owns.push(own);
      }
    const settled = new Set(owns.map((own) => own.counter));
    for (const own of pending) if (!settled.has(own.counter)) owns.push(own);
    if (owns.length === 0) {
      const state = await versions.state(at);
      return state === undefined ? undefined : { base: at, state, fixes: [], needs: at };
    }
    const from = Math.min(at, ...owns.map((own) => own.base));
    const floor = await View.floor(versions, writer, from, at, kept);
    if (floor === undefined) return undefined;
    const start = await versions.state(floor - 1);
    const rows = await versions.held(floor - 1, at);
    if (start === undefined || rows === undefined) return undefined;
    const lanes = new Lanes(start, writer);
    const state = start.clone();
    for (const row of rows) {
      lanes.row(Versions.placed(row));
      Versions.apply(state, row);
    }
    const fixes: Fix[] = [];
    for (const own of owns)
      lanes.integrate(state, own, VIEW + own.counter, true, { seq: undefined }, [], fixes);
    return {
      base: at,
      state,
      fixes,
      needs: Math.min(at, floor - 1),
      lanes: { lanes, from: Math.max(from, kept) },
    };
  }

  /**
   * `viewed` with one more pending record folded on, on the same branch, as {@link read} folds
   * it after the others: nothing when `viewed` folded none, or `own` stands below the branch's
   * oldest base, which moves the branch's floor. `viewed`'s state is taken, not copied.
   */
  static more(this: void, viewed: Viewed, own: Own): Viewed | undefined {
    const branch = viewed.lanes;
    if (branch === undefined || own.base < branch.from) return undefined;
    const fixes = [...viewed.fixes];
    branch.lanes.integrate(
      viewed.state,
      own,
      VIEW + own.counter,
      true,
      { seq: undefined },
      [],
      fixes,
    );
    return { ...viewed, fixes, lanes: branch };
  }

  static #below(this: void): EmbeddedInvariantError {
    return new EmbeddedInvariantError("sequencer: a base below the oldest the field keeps");
  }
}
