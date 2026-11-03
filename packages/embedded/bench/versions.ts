import type { ConvexClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Rest as RestRule } from "../../../docs/spec/search/versions.yaml";

const versions = makeFunctionReference<"query">("sequencer:versions");

/** One title's search versions as `sequencer:versions` answers them. */
interface Held {
  id: string;
  live: boolean;
  run: string | null;
  versions: { id: string; title: string | undefined; run: string | undefined }[];
  marked: string[];
  duties: number;
}

/** What a searched text's versions hold at rest ({@link RestRule}). */
export interface Rest {
  rows: number;
  live: number;
  /** Live rows holding exactly one version, equal to the text the row renders and its filter. */
  exact: number;
  /** Live rows holding no version, or more than one, or one that parts from the row. */
  wrong: number;
  /** Deleted rows still holding a version. */
  leaked: number;
  /** Settlements still owed, over every row. */
  duties: number;
  /** Marks held, over every row. */
  marks: number;
  /** Marks past one for each live row, and every mark of a deleted row. */
  leakedMarks: number;
  /** Versions past one for each live row, and every version of a deleted row. */
  leakedVersions: number;
  sample: string | undefined;
}

/**
 * The search versions of a set of titles at rest: watched until every settlement is run, then
 * judged against each title as the deployment renders it.
 */
export class Versions {
  constructor(private readonly hosted: ConvexClient) {}

  /**
   * Each of `ids`'s versions once no settlement is owed and every deleted row's pass collected its
   * versions.
   */
  async rest(titles: ReadonlyMap<string, string>, ids: readonly string[]) {
    const held = await new Promise<Held[]>((resolve) => {
      let stop = () => {};
      let done = false;
      stop = this.hosted.onUpdate(versions, { ids: [...ids] }, (answer) => {
        const rows = answer as Held[];
        const rested = rows.every(
          (row) => row.duties === 0 && (row.live || row.marked.length + row.versions.length === 0),
        );
        if (!rested || done) return;
        done = true;
        stop();
        resolve(rows);
      });
    });
    return Versions.judge(held, titles);
  }

  static judge(this: void, held: readonly Held[], titles: ReadonlyMap<string, string>): Rest {
    let sample: string | undefined;
    const parted = (row: Held): boolean => {
      const [version, ...more] = row.versions;
      const wrong =
        version === undefined ||
        more.length > 0 ||
        version.title !== titles.get(row.id) ||
        version.run !== row.run;
      if (wrong) sample ??= JSON.stringify({ row, title: titles.get(row.id) }).slice(0, 400);
      return wrong;
    };
    const live = held.filter((row) => row.live);
    const wrong = live.filter(parted).length;
    return {
      rows: held.length,
      live: live.length,
      exact: live.length - wrong,
      wrong,
      leaked: held.filter((row) => !row.live && row.versions.length > 0).length,
      duties: held.reduce((sum, row) => sum + row.duties, 0),
      marks: held.reduce((sum, row) => sum + row.marked.length, 0),
      leakedMarks: held.reduce(
        (sum, row) => sum + Math.max(0, row.marked.length - (row.live ? 1 : 0)),
        0,
      ),
      leakedVersions: held.reduce(
        (sum, row) => sum + Math.max(0, row.versions.length - (row.live ? 1 : 0)),
        0,
      ),
      sample,
    };
  }
}
