/**
 * `walker retained <n>...`: what the deployment keeps of a text of 100 chars whose live value never
 * grows while one writer inserts a char at its head and deletes it again `n` times, over the
 * component's own handlers on the in-memory store (`walker/sown.ts`): the bytes of the documents
 * each of the component's tables holds after the last fold, and of the pages alone, which
 * `docs/spec/fields/log.yaml`, Dead, leaves holding a dead run's id, length and anchor. Size is
 * reported, never gated, but for the ids it files: {@link Filed} holds them to about one row for
 * each run the pages hold, never one for each push or settle, so the documents of `fieldIds` are
 * at most the runs the pages hold.
 */
import schema from "../../src/component/schema";
import { DocumentSize } from "../../src/lib/size";
import { Keystrokes, type Scene } from "./sown";
import type { Filed } from "../../../../docs/spec/fields/log.yaml";

const SCENE: Scene = { name: "churn", writers: 1, rich: false, paste: 100, churn: true };

export class Retained {
  /** {@link Filed} */
  static async run(sizes: readonly number[]): Promise<{ lines: string[]; held: boolean }> {
    const lines: string[] = [];
    let held = true;
    for (const n of sizes) {
      const typing = await Keystrokes.open(SCENE);
      const rows = 1 + 2 * n;
      for (let at = 0; at < rows; at++) {
        await typing.write(at, rows);
        if ((at + 1) % 50 === 0 || at === rows - 1) await typing.settle();
      }
      const tables: Record<string, { documents: number; bytes: number }> = {};
      let total = 0;
      for (const name of Object.keys(schema.tables).sort()) {
        const held = [...typing.store.table(name).values()];
        if (held.length === 0) continue;
        const bytes = held.reduce((sum, doc) => sum + DocumentSize.value(doc), 0);
        tables[name] = { documents: held.length, bytes };
        total += bytes;
      }
      let runs = 0;
      for (const page of typing.store.table("fieldPages").values()) {
        const body: unknown = JSON.parse(String(page.body));
        const held = typeof body === "object" && body !== null ? Reflect.get(body, "r") : undefined;
        runs += Array.isArray(held) ? held.length : 0;
      }
      const filed = tables.fieldIds?.documents ?? 0;
      const pass = filed <= runs;
      held &&= pass;
      lines.push(
        `report ${JSON.stringify({ report: "retained text churn", live: 100, records: n, pages: tables.fieldPages ?? { documents: 0, bytes: 0 }, total, tables })}`,
        `gate ${JSON.stringify({ item: "Filed", gate: "retained text churn ids", unit: "fieldIds documents", n, m: n, at: filed, atM: runs, bound: "<= runs the pages hold", pass })}`,
      );
    }
    return { lines, held };
  }
}
