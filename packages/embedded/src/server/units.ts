import type { GenericDocument } from "convex/server";

import type { UnitPlacement } from "../component/placing";
import type { RoomUnit } from "../component/room";
import type { SealedHandle } from "../component/senders";
import { UnitRow } from "../component/unitrow";
import { compare } from "../lib/compare";
import { hostedError } from "../lib/error";
import { Embedded, type Placement } from "../schema/embedded";
import { Audiences } from "./audiences";
import type { Installation } from "./installation";
import type { Inline } from "../../../../docs/spec/fields/lineage.yaml";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";
import type {
  Inserted as InsertedRule,
  Joined,
  Sourced,
  Unframed,
} from "../../../../docs/spec/sync/peers.yaml";

/** {@link Unframed} */
export interface Celled {
  readonly fields: readonly string[];
  readonly stored: Embedded;
}

/** {@link Unframed} */
export class Units {
  /** {@link Unframed} */
  readonly #placements = new Map<string, { unit: Placement; units: ArrayBuffer }>();
  /** {@link Sourced} */
  #named: { held: ArrayBuffer; cells: ReadonlySet<string> } | undefined;
  /** {@link Unframed} */
  readonly #rooms = new Map<string, ArrayBuffer>();

  constructor(private readonly installation: Installation) {}

  /** {@link Sourced} */
  #sourced(stored: Embedded): ReadonlySet<string> {
    const { held } = stored;
    if (held === undefined) return new Set();
    const last = this.#named;
    if (last !== undefined && Units.#same(last.held, held)) return last.cells;
    const cells = Embedded.cells(stored.named);
    this.#named = { held, cells };
    return cells;
  }

  /** {@link Unframed} */
  static #same(this: void, left: ArrayBuffer | undefined, right: ArrayBuffer | undefined): boolean {
    if (left === right) return true;
    if (left === undefined || right === undefined || left.byteLength !== right.byteLength)
      return false;
    const a = new Uint8Array(left);
    const b = new Uint8Array(right);
    for (let at = 0; at < a.length; at++) if (a[at] !== b[at]) return false;
    return true;
  }

  /** {@link Unframed} */
  static #spelled(this: void, bytes: ArrayBuffer | undefined): string {
    if (bytes === undefined) return "";
    const all = new Uint8Array(bytes);
    let spelled = `${all.length}:`;
    for (let at = 0; at < all.length; at += 8192) {
      const units: number[] = [];
      for (let index = at; index < Math.min(all.length, at + 8192); index += 2)
        units.push(((all[index] ?? 0) << 8) | (all[index + 1] ?? 0));
      spelled += String.fromCharCode(...units);
    }
    return spelled;
  }

  /** {@link Unframed} */
  #roomed(room: string): ArrayBuffer {
    let digest = this.#rooms.get(room);
    if (digest === undefined) this.#rooms.set(room, (digest = UnitRow.room(room)));
    return digest;
  }

  /** {@link InsertedRule} */
  born(
    placing: UnitPlacement | undefined,
    table: string,
    room: unknown,
    fields: readonly string[],
  ): Placement | undefined {
    const cells = fields.filter((field) => !field.startsWith("_"));
    if (
      placing === undefined ||
      cells.length === 0 ||
      (!this.installation.roomed(table) && !placing.accounted)
    )
      return undefined;
    return placing.born(typeof room === "string" ? room : undefined, cells);
  }

  /** {@link Joined} */
  lodged(
    table: string,
    rowId: string,
    row: GenericDocument | undefined,
    cells: Iterable<string>,
  ): RoomUnit {
    const embedded = Embedded.decode(row);
    const room = this.installation.room(table, rowId, row, embedded);
    const { units: held, room: placed } = embedded;
    const sealed = this.#sealed(table, row);
    return {
      table,
      rowId,
      unit: "",
      ...(typeof room === "string" ? { room } : {}),
      cells: [...cells],
      ...(sealed.length === 0 ? {} : { sealed }),
      ...(held.length === 0 ? {} : { units: [...held] }),
      ...(placed === undefined ? {} : { placed }),
    };
  }

  /** {@link Audience} */
  #sealed(table: string, row: GenericDocument | undefined): SealedHandle[] {
    const fields = this.installation.sealed.get(table);
    if (row === undefined || fields === undefined) return [];
    const sealed: SealedHandle[] = [];
    for (const [field, value] of Object.entries(row)) {
      const declared = value instanceof ArrayBuffer ? fields.get(field) : undefined;
      if (declared === undefined || !(value instanceof ArrayBuffer)) continue;
      const handle = Audiences.handle(value);
      const { table: owner, audience } = declared;
      if (handle !== undefined) sealed.push({ field, audience, table: owner, handle });
    }
    return sealed;
  }

  /** {@link Inline} */
  stands(table: string, rowId: string, row: GenericDocument, embedded: Embedded): boolean {
    if (this.installation.audiences[table] === undefined) return true;
    const room = this.installation.room(table, rowId, row, embedded);
    return typeof room === "string" && Units.#same(this.#roomed(room), embedded.room);
  }

  /** {@link Unframed} */
  unit(
    table: string,
    rowId: string,
    row: GenericDocument | undefined,
    now: Embedded,
    written: Celled,
    cells_: ReadonlySet<string> | undefined,
  ): { unit: Placement; units: ArrayBuffer } | undefined {
    if (row === undefined || !this.installation.roomed(table)) return undefined;
    const { fields, stored } = written;
    const all = new Set(cells_);
    for (const field of fields) all.add(field);
    if (all.size === 0) return undefined;
    const steady = stored.room !== undefined && this.installation.audiences[table] === undefined;
    const digested = (): { room: unknown; digest: ArrayBuffer | undefined } => {
      const room = this.installation.room(table, rowId, row, now);
      return { room, digest: typeof room === "string" ? this.#roomed(room) : undefined };
    };
    let held = steady ? undefined : digested();
    const moves = held?.digest !== undefined && !Units.#same(held.digest, stored.room);
    const cells: string[] = [];
    if (moves) cells.push(...all);
    else {
      const sourced = this.#sourced(stored);
      for (const cell of all) if (!sourced.has(cell)) cells.push(cell);
    }
    cells.sort(compare);
    if (cells.length === 0) {
      if (Units.#same(now.held, stored.held) && Units.#same(now.room, stored.room))
        return undefined;
      const plain = stored.units.find(({ unit }) => unit === "");
      if (plain === undefined || stored.held === undefined) return undefined;
      return {
        unit: { unit: plain, ...(stored.room === undefined ? {} : { room: stored.room }) },
        units: stored.held,
      };
    }
    const { room, digest } = (held ??= digested());
    const key = [
      Units.#spelled(stored.held),
      Units.#spelled(stored.room),
      typeof room === "string" ? room : "",
      ...cells,
    ].join("\u0000");
    let placed = this.#placements.get(key);
    if (placed === undefined) {
      const unit = new UnitRow({
        unit: "",
        ...(digest === undefined ? {} : { room: digest }),
      }).unit(stored.units.find(({ unit }) => unit === "") ?? null, stored.room, [{}], cells);
      const units = stored.placing([unit]).held;
      if (units === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "a placed unit encodes no units");
      placed = { unit, units };
      this.#placements.set(key, placed);
    }
    return placed;
  }
}
