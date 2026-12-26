import type {
  FunctionArgs,
  FunctionReturnType,
  GenericDataModel,
  GenericQueryCtx,
} from "convex/server";

import { digest as digested, sameVersion, type Version } from "../component/chunked/version";
import { LIMITS } from "../lib/limits";
import { Rows } from "../lib/rows";
import { DocumentSize } from "../lib/size";
import type { Infer } from "convex/values";
import { Lineage } from "../component/sequenced/lineage";
import { fieldValue } from "../schema/field";
import { emptyValue } from "../sequence/schema";
import type { namedValidator } from "../lib/read";
import { Veiled } from "./veiled";
import type { EmbeddedComponent } from "./define";
import { HeldKind } from "./held";
import type { Installation } from "./installation";
import type { Held } from "./reader";
import type { Abreast as Rule } from "../../../../docs/spec/sync/pages.yaml";

type Texts = EmbeddedComponent["chunks"]["abreast"];
type Asked = FunctionArgs<Texts>["texts"][number];

type Read = FunctionReturnType<Texts>[number];
type Unstarted = Extract<Read, { kind: "unstarted" }>;

type Named = Infer<ReturnType<typeof namedValidator>>;

/** {@link Rule} */
export interface Text {
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly read:
    | Exclude<Read, Unstarted>
    | (Unstarted & { readonly row: { readonly version?: Version; readonly digest: string } });
}

/** {@link Rule} */
const ARGUED = LIMITS.functionArgumentBytes - LIMITS.documentBytes;

/** {@link Rule} */
export class Abreast {
  constructor(
    private readonly installation: Installation,
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
  ) {}

  /** {@link Rule} */
  async read(rows: readonly Held[], { writer, members, texts }: Named): Promise<Text[]> {
    const named = new Rows<Map<string, number>>();
    for (const [at, { table, rowId, name }] of texts.entries()) {
      const names = named.get(table, rowId);
      if (names === undefined) named.set(table, rowId, new Map([[name, at]]));
      else names.set(name, at);
    }
    type Seat = { row: Held; name: string; digest: string; asked: Asked };
    const listed: (Seat | undefined)[] = texts.map(() => undefined);
    for (const row of rows) {
      const { table, rowId } = row;
      const names = named.get(table, rowId);
      if (names === undefined) continue;
      const kinds = this.installation.kinds.get(table);
      const merged = this.installation.mergeFields.get(table);
      for (const [name, at] of names) {
        const kind = HeldKind.decode(kinds?.get(name));
        const text = texts[at];
        if (kind === undefined || text === undefined) continue;
        const stored = fieldValue(row.row, name);
        if (
          stored !== undefined &&
          (merged?.has(name) !== true || Veiled.decode(row.row[name]) !== undefined)
        )
          continue;
        const value = stored ?? emptyValue(kind) ?? null;
        const digest = digested(value);
        const entry = row.embedded.version(name);
        const pair = text.row;
        if (pair !== undefined && pair.digest === digest && sameVersion(pair.version, entry))
          continue;
        listed[at] = {
          row,
          name,
          digest,
          asked: {
            field: Lineage.ref(table, rowId, name),
            rowId,
            kind,
            row: { value, digest },
            ...(entry === undefined ? {} : { entry }),
            named: {
              ...(text.version === undefined ? {} : { version: text.version }),
              adopted: text.adopted === true,
            },
          },
        };
      }
    }
    const asked = listed.flatMap((text) => (text === undefined ? [] : [text]));
    if (asked.length === 0) return [];
    const writers = { ...(writer === undefined ? {} : { writer }), members };
    let argued = DocumentSize.value(writers);
    const sent: Asked[] = [];
    for (const {
      asked: { row, ...text },
    } of asked.slice(0, LIMITS.arrayItems)) {
      argued += DocumentSize.value(text);
      if (argued > ARGUED) break;
      const bytes = DocumentSize.value(row);
      if (row === undefined || argued + bytes > ARGUED) sent.push(text);
      else {
        argued += bytes;
        sent.push({ ...text, row });
      }
    }
    const answers = await this.ctx.runQuery(this.installation.component.chunks.abreast, {
      ...writers,
      texts: sent,
    });
    return asked.map(({ row: { table, rowId }, name, digest, asked: text }, at): Text => {
      const answer = answers[at] ?? ({ kind: "left", room: "passed" } as const);
      const read =
        answer.kind === "unstarted"
          ? {
              ...answer,
              row: { ...(text.entry === undefined ? {} : { version: text.entry }), digest },
            }
          : answer;
      return { table, rowId, name, read };
    });
  }
}
