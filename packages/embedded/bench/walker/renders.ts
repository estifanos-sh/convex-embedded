/**
 * The index ranges `sequencer.render` reads a row of `n` and `10n` rows a replica inserted, past a
 * render of none, by index (docs/spec/storage/component/heads.md, Ranged).
 */
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Minted } from "../../src/lib/minted";
import { Writer } from "../../src/sequence/id";
import { Base } from "../../src/component/sequenced/base";
import { Hosted } from "../../src/component/sequenced/hosted";
import { Insertions } from "../../src/component/sequenced/insertions";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Writes } from "../../src/component/sequenced/writes";
import { render } from "../../src/component/sequencer";
import type { MutationCtx } from "../../src/component/server";
import type { Kind } from "../../src/sequence/schema";
import { Deployment, type Spent } from "./deployment";

const TABLE = "titles";
type Fields = readonly { field: string; kind: Kind }[];
const TITLE: Fields = [{ field: "title", kind: { kind: "text" } }];
const TAGGED: Fields = [
  ...TITLE,
  { field: "tags", kind: { kind: "list", item: { kind: "value" } } },
];

export interface Rendered {
  readonly rows: number;
  readonly answered: number;
  readonly short: string | undefined;
  readonly opened: number;
  readonly ranges: number;
  readonly fixed: number;
  readonly perField: number;
  readonly perRow: number;
  readonly by: Record<string, number>;
}

export class RenderCost {
  static async render(
    this: void,
    n: number,
    fields: Fields,
    shown: Fields,
    carry: boolean,
  ): Promise<Rendered> {
    const deployment = new Deployment();
    await deployment.run("stamp", async (ctx: MutationCtx) => {
      await ctx.db.insert("contracts", { wire: CURRENT_WIRE_CONTRACT_ID, resetting: false });
    });
    const rowIds: string[] = [];
    for (let at = 0; at < n; at++) {
      const bits = new Uint8Array(16);
      bits.fill(9, 0, 8);
      new DataView(bits.buffer).setBigUint64(8, BigInt(at));
      const lineage = Minted.text(TABLE, bits);
      const rowId = `${TABLE}|h${at.toString().padStart(6, "0")}`;
      rowIds.push(rowId);
      await deployment.run("seed", async (ctx: MutationCtx) => {
        await new Insertions(ctx.db).insert(
          [{ table: TABLE, id: rowId, ordinal: 0, lineage }],
          at,
          "owner",
        );
        for (const { field, kind } of fields) {
          const ref = Lineage.ref(TABLE, lineage, field);
          const start = Writes.empty(ref, kind, { table: TABLE, rowId, field }, undefined, lineage);
          const value = kind.kind === "text" ? `Row ${at}: ten words of a title` : [`tag ${at}`];
          await new Hosted(ref, kind).write(ctx, Base.empty(kind), value, start, true, undefined);
          await new Writes(ctx.db).ensure();
        }
      });
    }
    const call = async (ids: readonly string[]) =>
      await deployment.call<{ rows: { fields: { opened?: unknown }[] }[]; short?: string }>(
        "render",
        render,
        {
          rows: ids.map((rowId) => ({ table: TABLE, rowId, fields })),
          built: shown.map(({ field }) => field),
          ...(carry
            ? { carry: { writer: Writer.replica("reader").bytes.slice().buffer, ids: [] } }
            : {}),
        },
      );
    const { spent: none } = await call([]);
    const { result, spent } = await call(rowIds);
    const rendered = result.rows.length * shown.length;
    return {
      rows: n,
      answered: result.rows.length,
      short: result.short,
      opened: result.rows
        .flatMap(({ fields }) => fields)
        .filter(({ opened }) => opened !== undefined).length,
      ranges: spent.databaseQueries,
      fixed: none.databaseQueries,
      perField: +((spent.databaseQueries - none.databaseQueries) / Math.max(1, rendered)).toFixed(
        3,
      ),
      perRow: +(
        (spent.databaseQueries - none.databaseQueries) /
        Math.max(1, result.rows.length)
      ).toFixed(3),
      by: RenderCost.#by(spent, none),
    };
  }

  static #by(this: void, spent: Spent, none: Spent): Record<string, number> {
    return Object.fromEntries(
      [...spent.ranges]
        .map(([index, count]): [string, number] => [index, count - (none.ranges.get(index) ?? 0)])
        .filter(([, count]) => count !== 0),
    );
  }

  static async lines(this: void): Promise<{ lines: string[]; flat: boolean }> {
    const [n, m] = [500, 5_000];
    const lines: string[] = [];
    for (const [name, fields, shown, carry] of [
      ["a text", TITLE, TITLE, false],
      ["a text and a list", TAGGED, TAGGED, false],
      ["a text and a list, carried", TAGGED, TAGGED, true],
      ["a text shown, a list not", TAGGED, TITLE, false],
    ] as const) {
      const [few, many] = [
        await RenderCost.render(n, fields, shown, carry),
        await RenderCost.render(m, fields, shown, carry),
      ];
      lines.push(
        ...[few, many].map((cost) => `render ${JSON.stringify({ fields: name, ...cost })}`),
      );
      lines.push(
        `gate ${JSON.stringify({ item: "R1", gate: `render ranges a row (${name}) (TS)`, unit: "index ranges a rendered row reads", n, m, at: few.perRow, atM: many.perRow, bound: "<= 1x", pass: few.answered === n && many.perRow <= few.perRow })}`,
      );
    }
    return {
      lines,
      flat: lines.every((line) => !line.startsWith("gate") || line.includes('"pass":true')),
    };
  }
}
