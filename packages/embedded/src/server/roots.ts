import type { GenericDataModel, GenericDatabaseReader, GenericDocument } from "convex/server";
import type { GenericId } from "convex/values";

import type { Stood } from "../component/carrier";
import { Keyrings } from "../component/keyring";
import { Minted } from "../lib/minted";
import { readEntry } from "../lib/sealed";
import { Embedded } from "../schema/embedded";
import type { Installation } from "./installation";
import type { Borne, Hosted } from "../../../../docs/spec/sync/keys.yaml";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";
import type { Looked } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Borne} */
export interface Rows {
  id(table: string, row: string): GenericId<string> | null;
  get(table: string, id: GenericId<string>): Promise<GenericDocument | null>;
}

/** {@link Borne} */
interface Inserted {
  readonly table: string;
  readonly id: string;
}

/** {@link Hosted}, {@link Borne} */
export class Roots {
  constructor(private readonly db: GenericDatabaseReader<GenericDataModel>) {}

  /** {@link Inline} */
  async lineage(table: string, id: string): Promise<string | undefined> {
    const normalized = this.db.normalizeId(table, id);
    const row = normalized === null ? null : await this.db.get(normalized);
    return row === null ? undefined : (Embedded.decode(row).lineage ?? id);
  }

  /** {@link Borne} */
  async stood(
    installation: Installation,
    reader: Rows,
    principal: string,
    {
      calls,
      inserted,
    }: { calls: readonly { entries: readonly ArrayBuffer[] }[]; inserted: readonly Inserted[] },
  ): Promise<Stood[]> {
    const seats = new Map<string, string[]>();
    const born = new Map<string, string>();
    for (const { table, id } of inserted) {
      const normalized = reader.id(table, id);
      if (normalized !== null) born.set(`${table}\u0000${normalized}`, id);
      const readers = installation.memberships.get(table);
      if (readers === undefined || normalized === null) continue;
      const seat = await reader.get(table, normalized);
      const audience = seat?.[readers.audience];
      if (seat?.[readers.field] !== principal || typeof audience !== "string") continue;
      const key = `${readers.table}\u0000${audience}`;
      const held = seats.get(key);
      if (held === undefined) seats.set(key, [id]);
      else held.push(id);
    }
    const stood = new Map<string, Stood>();
    for (const { entries } of calls) {
      const [first] = entries;
      if (first === undefined) continue;
      const { op } = Keyrings.decoded(first, readEntry, "a root").body;
      if (op.op !== "root" || op.name.kind !== "row") continue;
      const { table, row } = op.name;
      const key = `${table}\u0000${row}`;
      if (stood.has(key)) continue;
      const id = reader.id(table, row);
      const found = id === null ? null : await reader.get(table, id);
      const placed = installation.placements.keyed[table];
      const stated = found?.[placed?.field ?? ""];
      const own = id === null ? undefined : born.get(`${table}\u0000${id}`);
      stood.set(key, {
        table,
        row,
        lineaged:
          Minted.owner(row) === table ||
          (found !== null && id !== null && (Embedded.decode(found).lineage ?? id) === row),
        stands: found !== null,
        keyless: placed !== undefined && stated !== undefined && stated !== placed.keyed,
        seats: id === null ? [] : (seats.get(`${table}\u0000${id}`) ?? []),
        born: own === undefined ? [] : [own],
      });
    }
    return [...stood.values()];
  }

  /** {@link Borne}, {@link Looked} */
  async marked<Call extends { entries: readonly ArrayBuffer[] }>(
    call: Call,
  ): Promise<Call | (Call & { unlineaged: true })> {
    const [first] = call.entries;
    if (first === undefined) return call;
    const { op } = Keyrings.decoded(first, readEntry, "a root").body;
    if (op.op !== "root" || op.name.kind !== "row") return call;
    const { table, row } = op.name;
    if (Minted.owner(row) === table || (await this.lineage(table, row)) === row) return call;
    return { ...call, unlineaged: true };
  }
}
