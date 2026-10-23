/**
 * The page answer's files, held (the audit's C6): a page of `rows` rows each naming a file, one
 * row changed. An answer reads every file once (`named`), so the page's watch depends on each, but
 * looks up a URL and sends an entry only for the files of the changed row (`files` over the rows
 * sent): what is counted is those URL lookups and the bytes of the entries sent.
 */
import { Page } from "../../src/server/page";
import type { Installation } from "../../src/server/installation";

type Counted = { urls: number; bytes: number };

export class FilesCost {
  static async run(rows: number): Promise<Counted> {
    const installation = {
      walks: new Map([
        [
          "notes",
          { references: (fields: { file: string }) => [{ id: fields.file, tables: ["_storage"] }] },
        ],
      ]),
    };
    const page = new Page(installation as unknown as Installation);
    const counted: Counted = { urls: 0, bytes: 0 };
    const ctx = {
      db: {
        system: {
          normalizeId: (_table: string, id: string) => id,
          get: async (_table: string, id: string) => ({
            _id: id,
            _creationTime: 1,
            sha256: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            size: 1,
          }),
        },
      },
      storage: {
        getUrl: async (id: string) => {
          counted.urls += 1;
          return `https://files.example/${id}`;
        },
      },
    };
    const all = Array.from({ length: rows }, (_, at) => ({
      table: "notes",
      rowId: `notes|${at}`,
      fields: { file: `file${String(at).padStart(6, "0")}` },
      mergeFields: [],
    }));
    const probe = page as unknown as {
      named(ctx: object, rows: object[]): Promise<{ rows: object[]; stored: object }>;
      files(ctx: object, sent: object[], stored: object): Promise<object[]>;
    };
    const named = await probe.named(ctx, all);
    const files = await probe.files(ctx, named.rows.slice(0, 1), named.stored);
    counted.bytes = JSON.stringify(files).length;
    return counted;
  }
}
