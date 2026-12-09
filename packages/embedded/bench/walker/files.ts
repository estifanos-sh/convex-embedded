/**
 * The page answer's files, held (the audit's C6): a page of `rows` rows each naming a file, one
 * row changed. An answer reads every file once (`Answer.of`), so the page's watch depends on each,
 * but looks up a URL and sends an entry only for the files of the changed row: what is counted is
 * those URL lookups and the bytes of the entries sent.
 */
import { Answer } from "../../src/server/answer";
import type { Installation } from "../../src/server/installation";
import type { QueryRow } from "../../src/server/query";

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
      roomed: () => false,
    } as unknown as Installation;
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
    } as unknown as Parameters<typeof Answer.of>[0];
    const items = Array.from({ length: rows }, (_, at) => ({
      _id: `notes|${at}`,
      file: `file${String(at).padStart(6, "0")}`,
    }));
    const joined: QueryRow[] = items.map((fields) => ({
      table: "notes",
      rowId: fields._id,
      fields,
      mergeFields: [],
    }));
    const value = { page: items };
    const returned = Answer.disclosed(value, joined);
    const everything = await Answer.of(ctx, installation, value, joined, returned, [], {
      known: new ArrayBuffer(0),
      whole: false,
    });
    counted.urls = 0;
    const answered = await Answer.of(ctx, installation, value, joined, returned, [], {
      known: everything.prints.slice(8),
      whole: false,
    });
    counted.bytes = JSON.stringify(answered.files).length;
    return counted;
  }
}
