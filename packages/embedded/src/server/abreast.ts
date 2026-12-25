import type { FunctionArgs, FunctionReturnType } from "convex/server";

import { digest as digested, sameVersion, type Version } from "../component/chunked/version";
import { LIMITS } from "../lib/limits";
import { Rows } from "../lib/rows";
import { DocumentSize } from "../lib/size";
import { Lineage } from "../component/sequenced/lineage";
import { Embedded } from "../schema/embedded";
import { fieldValue } from "../schema/field";
import { emptyValue } from "../sequence/schema";
import type { Listed, Named } from "./answer";
import type { Bounds } from "./bounds";
import type { EmbeddedComponent } from "./define";
import { HeldKind } from "./held";
import type { Installation } from "./installation";
import type { QueryRow } from "./query";
import type { Abreast as Rule } from "../../../../docs/spec/sync/pages.yaml";

type Texts = EmbeddedComponent["chunks"]["abreast"];
type Asked = FunctionArgs<Texts>["texts"][number];

type Read = FunctionReturnType<Texts>["texts"][number];
type Unstarted = Extract<Read, { kind: "unstarted" }>;

/** {@link Rule} */
export interface Text {
  readonly name: string;
  readonly read:
    | Exclude<Read, Unstarted>
    | (Unstarted & { readonly row: { readonly version?: Version; readonly digest: string } });
}

/** {@link Rule} */
export type Brought = ReadonlyMap<QueryRow, readonly Text[]>;

/** {@link Rule} */
const ARGUED = LIMITS.functionArgumentBytes - LIMITS.documentBytes;

/** {@link Rule} */
export class Abreast {
  constructor(
    private readonly installation: Installation,
    private readonly bounds: Bounds,
  ) {}

  /** {@link Rule} */
  async read(changes: readonly Listed[], { writer, members, texts }: Named): Promise<Brought> {
    const named = new Rows<Map<string, number>>();
    for (const [at, { table, rowId, name }] of texts.entries()) {
      const names = named.get(table, rowId);
      if (names === undefined) named.set(table, rowId, new Map([[name, at]]));
      else names.set(name, at);
    }
    type Seat = { row: QueryRow; name: string; digest: string; asked: Asked };
    const listed: (Seat | undefined)[] = texts.map(() => undefined);
    for (const { row } of changes) {
      const { table, rowId } = row;
      const names = named.get(table, rowId);
      if (names === undefined) continue;
      const kinds = this.installation.kinds.get(table);
      const digests = new Map(row.merged.map(({ field, digest }) => [field, digest]));
      for (const [name, at] of names) {
        const kind = HeldKind.decode(kinds?.get(name));
        const text = texts[at];
        if (kind === undefined || text === undefined || row.lazy?.includes(name) === true) continue;
        const stored = fieldValue(row.fields, name);
        const merged = digests.get(name);
        if ((stored === undefined) !== (merged === undefined)) continue;
        const value = stored ?? emptyValue(kind) ?? null;
        const digest = merged ?? digested(value);
        const entry = Embedded.entry(row.embedded, name);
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
    const brought = new Map<QueryRow, Text[]>();
    if (asked.length === 0) return brought;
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
    const answers = await this.bounds.abreast(this.installation.component.chunks.abreast, {
      ...writers,
      texts: sent,
    });
    for (const [at, { row, name, digest, asked: text }] of asked.entries()) {
      const answer = answers[at] ?? ({ kind: "left", room: "passed" } as const);
      const read =
        answer.kind === "unstarted"
          ? {
              ...answer,
              row: { ...(text.entry === undefined ? {} : { version: text.entry }), digest },
            }
          : answer;
      const texts = brought.get(row);
      if (texts === undefined) brought.set(row, [{ name, read }]);
      else texts.push({ name, read });
    }
    return brought;
  }
}
