import { EmbeddedInvariantError } from "../../lib/error";
import { Writer } from "../../sequence/id";
import { type Fix, Lanes, type Own } from "../../sequence/lanes";
import { type State, VIEW } from "../../sequence/state";
import { Bytes } from "./bytes";
import { Versions } from "./versions";

/** `B` for a record of a kind other than text: the state, and the repairs it made. */
export interface Viewed {
  readonly state: State;
  readonly fixes: readonly Fix[];
  /** The oldest seq the record's placement reads the log from. */
  readonly needs: number;
  /** The writer's branch the pending records were folded on, and the oldest base it stands on. */
  readonly lanes?: { readonly lanes: Lanes; readonly from: number };
}

/**
 * `B` for a record of a kind other than text (protocol §4.2): canonical(base), and the writer's
 * pending records (its merged records canonical(base) lacks) folded on top by the walker on the
 * writer's branch, from the oldest base any of them, or any of its entries past it, stands on.
 * Every read is of immutable documents: the bases, and log pages that exist before the push.
 */
export class View {
  constructor(private readonly versions: Versions) {}

  /**
   * The seq a writer's branch loads from (§4.4's fixpoint): below `from` and below the base of
   * every one of the writer's entries the log holds past it through `through`, repeated over the
   * entries each lowering uncovers.
   */
  static async floor(
    versions: Versions,
    writer: Writer,
    from: number,
    through: number,
  ): Promise<number> {
    let floor = from;
    let rows = await versions.rows(from, through);
    for (;;) {
      const low = floor;
      for (const row of rows)
        if (row.own !== undefined && new Writer(Bytes.of(row.writer)).equals(writer))
          floor = Math.min(floor, row.base);
      if (floor >= low) return floor + 1;
      rows = await versions.rows(floor, low);
    }
  }

  async read(writer: Writer, base: number, pending: readonly Own[]): Promise<Viewed> {
    const versions = this.versions;
    if (pending.length === 0) {
      const state = await versions.state(base);
      if (state === undefined) throw View.#below();
      return { state, fixes: [], needs: base };
    }
    const from = Math.min(base, ...pending.map((own) => own.base));
    const floor = await View.floor(versions, writer, from, base);
    const start = await versions.state(floor - 1);
    if (start === undefined) throw View.#below();
    const lanes = new Lanes(start, writer);
    const state = start.clone();
    for (const row of await versions.rows(floor - 1, base)) {
      lanes.row(Versions.placed(row));
      Versions.apply(state, row);
    }
    const fixes: Fix[] = [];
    for (const own of pending)
      lanes.integrate(state, own, VIEW + own.counter, true, { seq: undefined }, [], fixes);
    return { state, fixes, needs: Math.min(base, floor - 1), lanes: { lanes, from } };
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
    return { state: viewed.state, fixes, needs: viewed.needs, lanes: branch };
  }

  static #below(this: void): EmbeddedInvariantError {
    return new EmbeddedInvariantError("sequencer: a base below the oldest the field keeps");
  }
}
