import { compare } from "../lib/compare";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { Reader } from "../lib/reader";
import { Writer } from "../lib/writer";
import { Marks } from "../sequence/room/marks";
import { type Era, Rank } from "../sequence/room/rank";
import { Reference } from "../sequence/room/reference";
import type { Placement, Unit } from "../schema/embedded";
import type { Rendered, RoomUnit } from "./room";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";

export const REFERENCE = 60;

/** {@link Ranked} */
export class UnitRow {
  constructor(private readonly place: Pick<RoomUnit, "table" | "rowId" | "unit" | "room">) {}

  /** {@link Ranked} */
  unit(
    held: Unit | null,
    was: ArrayBuffer | undefined,
    records: readonly Rendered[],
    cells: readonly string[],
  ): Placement {
    const { table, rowId, unit, room } = this.place;
    const last = records.at(-1) ?? {};
    const marks =
      held !== null && records.every(({ frame }) => frame === undefined)
        ? held.marks
        : UnitRow.#marked(held, records);
    const sources = held === null ? [] : UnitRow.#sources(held.sources);
    const named = new Map((held?.cells ?? []).map(({ cell, source }) => [cell, sources[source]]));
    const source =
      last.frame?.reference ??
      UnitRow.#synthesized({ table, rowId, unit }, last, held, sources, named, cells, records);
    const bytes = Writer.encode((out) => source.encode(out), REFERENCE);
    for (const cell of cells) named.set(cell, bytes);
    const kept: Uint8Array[] = [];
    const indexed = new Map<Uint8Array, number>();
    const cellsOut: { cell: string; source: number }[] = [];
    for (const [cell, source] of named) {
      if (source === undefined) continue;
      let index = indexed.get(source);
      if (index === undefined) {
        index = kept.findIndex(
          (other) =>
            other.length === source.length && other.every((byte, at) => byte === source[at]),
        );
        if (index < 0) index = kept.push(source) - 1;
        indexed.set(source, index);
      }
      cellsOut.push({ cell, source: index });
    }
    cellsOut.sort((a, b) => compare(a.cell, b.cell));
    const rendered = room === undefined ? undefined : UnitRow.room(room);
    const moved =
      unit === "" &&
      rendered !== undefined &&
      !(
        was !== undefined &&
        was.byteLength === rendered.byteLength &&
        new Uint8Array(rendered).every((byte, at) => byte === new Uint8Array(was)[at])
      );
    const arrival = last.frame?.arrives === true ? last.frame.reference : undefined;
    const epoch = moved
      ? arrival === undefined
        ? undefined
        : Writer.encode((out) => arrival.encode(out), REFERENCE).slice().buffer
      : held?.epoch;
    const placed = unit === "" ? (rendered ?? was) : undefined;
    return {
      unit: {
        unit,
        ...(epoch === undefined ? {} : { epoch }),
        marks,
        sources: Writer.encode((out) => {
          out.count(kept.length);
          for (const source of kept) out.raw(source);
        }).slice().buffer,
        cells: cellsOut,
      },
      ...(placed === undefined ? {} : { room: placed }),
    };
  }

  /** {@link Ranked} */
  static #marked(this: void, held: Unit | null, records: readonly Rendered[]): ArrayBuffer {
    const marks =
      held === null ? new Marks() : Marks.decode(new Reader(new Uint8Array(held.marks)));
    for (const { frame } of records)
      if (frame !== undefined)
        marks.take(frame.scope, frame.reference.author, frame.reference.turn);
    return Writer.encode((out) => marks.encode(out)).slice().buffer;
  }

  /** {@link Ranked} */
  static #synthesized(
    this: void,
    { table, rowId, unit }: Pick<RoomUnit, "table" | "rowId" | "unit">,
    by: Rendered,
    held: { marks: ArrayBuffer; sources: ArrayBuffer } | null,
    sources: readonly Uint8Array[],
    named: ReadonlyMap<string, Uint8Array | undefined>,
    cells: readonly string[],
    records: readonly Rendered[],
  ): Reference {
    const decoded = new Map(sources.map((bytes) => [bytes, Reference.decode(new Reader(bytes))]));
    let era: Era = { successions: 0, removals: 0 };
    for (const { era: seen } of decoded.values()) if (Rank.eras(seen, era) > 0) era = seen;
    for (const { frame } of records)
      if (frame !== undefined && Rank.eras(frame.reference.era, era) > 0) era = frame.reference.era;
    let depth = 0n;
    for (const cell of cells) {
      const replaced = named.get(cell);
      const reference = replaced === undefined ? undefined : decoded.get(replaced);
      if (reference === undefined) continue;
      if (Rank.eras(reference.era, era) === 0 && reference.depth > depth) depth = reference.depth;
    }
    const digest = new Hasher(Domain.ROOM_SOURCE);
    if (by.writer !== undefined && by.counter !== undefined)
      digest
        .fixed(Hex.decode(by.writer) ?? new Uint8Array(16))
        .fixed(Writer.encode((out) => out.u64(BigInt(by.counter ?? 0)), 8));
    else
      digest
        .text(table)
        .text(rowId)
        .text(unit)
        .bytes(new Uint8Array(held?.marks ?? new ArrayBuffer(0)))
        .bytes(new Uint8Array(held?.sources ?? new ArrayBuffer(0)));
    return new Reference(
      { account: 0, device: 0 },
      Math.min(by.counter ?? 0, 0xffffffff),
      digest.finish(),
      era,
      depth + 1n,
    );
  }

  /** {@link Ranked} */
  static room(this: void, room: string): ArrayBuffer {
    return new Hasher(Domain.PLAIN).text(room).finish().slice().buffer;
  }

  static #sources(this: void, bytes: ArrayBuffer): Uint8Array[] {
    const input = new Reader(new Uint8Array(bytes));
    return Array.from({ length: input.count() }, () => input.take(REFERENCE));
  }
}
