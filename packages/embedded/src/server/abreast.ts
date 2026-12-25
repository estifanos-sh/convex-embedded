import type { FunctionArgs, FunctionReturnType } from "convex/server";

import { sameVersion } from "../component/chunked/version";
import { LIMITS } from "../lib/limits";
import { Cells } from "../lib/cells";
import { DocumentSize } from "../lib/size";
import { Lineage } from "../component/sequenced/lineage";
import { Embedded } from "../schema/embedded";
import { fieldValue } from "../schema/field";
import type { Listed, Named } from "./answer";
import type { Bounds } from "./bounds";
import type { EmbeddedComponent } from "./define";
import { HeldKind } from "./held";
import type { Installation } from "./installation";
import type { QueryRow } from "./query";
import type { Abreast as Rule } from "../../../../docs/spec/sync/pages.yaml";

type Texts = EmbeddedComponent["chunks"]["abreast"];
type Asked = FunctionArgs<Texts>["texts"][number];

/** {@link Rule} */
export interface Text {
  readonly name: string;
  readonly read: FunctionReturnType<Texts>["texts"][number];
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
    const named = new Cells<{ readonly at: number; readonly text: Named["texts"][number] }>();
    for (const [at, text] of texts.entries())
      named.set(text.table, text.rowId, text.name, { at, text });
    const listed: ({ row: QueryRow; name: string; asked: Asked } | undefined)[] = texts.map(
      () => undefined,
    );
    const rest: { row: QueryRow; name: string; asked: Asked }[] = [];
    for (const { row } of changes) {
      const { table, rowId } = row;
      const kinds = this.installation.kinds.get(table);
      for (const { field: name, digest } of row.merged) {
        const kind = HeldKind.decode(kinds?.get(name));
        const value = fieldValue(row.fields, name);
        if (kind === undefined || value === undefined) continue;
        const held = named.get(table, rowId, name);
        const entry = Embedded.entry(row.embedded, name);
        const pair = held?.text.row;
        if (pair !== undefined && pair.digest === digest && sameVersion(pair.version, entry))
          continue;
        const text = {
          row,
          name,
          asked: {
            field: Lineage.ref(table, rowId, name),
            rowId,
            kind,
            row: { value, digest },
            ...(entry === undefined ? {} : { entry }),
            ...(held === undefined
              ? {}
              : {
                  named: {
                    ...(held.text.version === undefined ? {} : { version: held.text.version }),
                    adopted: held.text.adopted === true,
                  },
                }),
          },
        };
        if (held === undefined) rest.push(text);
        else listed[held.at] = text;
      }
    }
    const asked = [...listed.flatMap((text) => (text === undefined ? [] : [text])), ...rest];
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
    for (const [at, { row, name }] of asked.entries()) {
      const read = answers[at] ?? ({ kind: "left", room: "passed" } as const);
      const texts = brought.get(row);
      if (texts === undefined) brought.set(row, [{ name, read }]);
      else texts.push({ name, read });
    }
    return brought;
  }
}
