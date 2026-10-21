/**
 * The page answer's files, held (the audit's C6): a page of `rows` rows each naming a file, one
 * row changed. An answer reads every file once, so the page's watch depends on each, but looks up
 * a URL and sends a full entry only for the files of the changed row. The others are named by id
 * alone, as the page's members are, so those ids are not counted: what is counted is the bytes of
 * the entries that carry a file.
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
    const files = (await (
      page as unknown as {
        files(ctx: object, rows: object[], changed: object[]): Promise<unknown>;
      }
    ).files(ctx, all, all.slice(0, 1))) as { file?: unknown }[];
    counted.bytes = JSON.stringify(files.filter((entry) => "file" in entry)).length;
    return counted;
  }
}
