import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference, type FunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Gate } from "./gate";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import type { Setting } from "./search";
import { EXPECTED, type Demo } from "./session";
import { BrowserReplica } from "./tabs/replica";
import { Verdict } from "./verdict";
import type { Settled } from "../../../docs/spec/fields/log.yaml";
import type { Upgraded } from "../../../docs/spec/queries/watches.yaml";

type Query = FunctionReference<"query">;

const query = (name: string): Query => makeFunctionReference<"query">(name);
const mutation = (name: string) => makeFunctionReference<"mutation">(name);

const READ = query("documents:read");
const LIST = query("documents:list");
const SEARCH = query("documents:search");
const OUTLINE = query("documents:outline");
const BLOCK = query("documents:block");
const BLOCKS = query("documents:blocks");
const META = query("meta:get");
const REVIEW = query("review:get");
const FILES = query("files:list");
const RESOLVE = query("files:resolve");
const REVISIONS = query("rev:list");
const WRITE = mutation("documents:write");
const DELETE = mutation("documents:del");
const EDIT_TITLE = mutation("documents:editTitle");
const INSERT = mutation("blocks:insert");
const EDIT = mutation("blocks:edit");
const LIKES = mutation("meta:updateLikes");
const TAGS = mutation("meta:updateTags");
const SAVE = mutation("rev:create");

const OTHERS = 64;
const TITLE = "Opened";
const TYPED = "typed offline";
const EDITED = `${TITLE} edited!`;
const WRITTEN = `${TYPED}!`;
const LIKED = 2;
const PAGE = { numItems: 32, cursor: null };

type Outcome = string;

interface Rows {
  listed: number;
  blocks: number;
  metas: number;
}

interface Write {
  readonly name: string;
  readonly outcome: Outcome;
}

interface Read {
  readonly name: string;
  readonly outcome: Outcome;
  readonly rows: number | undefined;
}

interface Report {
  listBytes: { rows: number; whole: number; projected: number };
  held: Rows;
  stored: Rows;
  unheld: { outcome: string; gone: boolean | undefined };
  writes: Write[];
  reads: Read[];
  shown: Rows;
  shownTitle: string | undefined;
  shownText: string | undefined;
  deployment: Rows;
  deployedTitle: string | undefined;
  deployedText: string | undefined;
  deployedLikes: number | undefined;
  device: Rows;
  thrown: string[];
}

const KIND = { type: "paragraph", props: {} };

const asList = (answer: unknown): unknown[] => {
  if (Array.isArray(answer)) return answer;
  const page: unknown = Object(answer).page;
  return Array.isArray(page) ? page : [];
};

const texts = (answer: unknown): string[] =>
  asList(answer).flatMap((row): string[] => {
    const text: unknown = Object(Object(row).content).text;
    return typeof text === "string" ? [text] : [];
  });

const titleOf = (answer: unknown): string | undefined => {
  const title: unknown = Object(asList(answer)[0]).title;
  return typeof title === "string" ? title : undefined;
};

const idOf = (answer: unknown): string => {
  const id: unknown = Object(answer)._id;
  if (typeof id !== "string") throw new Error("drafts: a write named no row");
  return id;
};

/**
 * The `drafts` product check ({@link Upgraded}): the notes demo's editing with no network. Online
 * the demo's page opens one document, the deployment lists {@link OTHERS} more, then the browser's
 * network and the hop go down. Offline the page's own inputs retitle the document and type into a
 * block, and its client likes, tags, saves a revision and deletes a document never opened; every
 * query the page holds reads back what the writes left, each read named `answered`, `pending` or
 * `loading`. The network returns: the deployment shows each write and the device reads as it does.
 * The rows the device and the deployment hold are reported at each point. It writes
 * `PREFIX.backend.SCALE.drafts.json` and exits 1 when red.
 */
export class DraftsCheck {
  private readonly tag = crypto.randomUUID().replaceAll("-", "").slice(0, 8);
  private readonly opened = `drafts-${this.tag}-opened`;
  private readonly hosted: ConvexHttpClient;
  private readonly gate: Gate;

  constructor(
    private readonly setting: Setting,
    private readonly browser: string,
    private readonly demo: Demo,
  ) {
    this.hosted = new ConvexHttpClient(demo.url);
    this.gate = new Gate(new URL(demo.url), "hang");
  }

  async run(): Promise<void> {
    const { scale, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "drafts", this.browser);
    verdict.watch();
    const guard = setTimeout(() => verdict.fail("drafts stalled past its guard"), guardMs);
    const started = performance.now();
    await this.gate.open(this.demo.port);
    this.gate.raise();
    const device = new BrowserReplica(
      this.browser,
      join(stores, `drafts-${this.tag}`),
      this.demo.built,
      `http://127.0.0.1:${this.demo.port}`,
      1,
      "",
      true,
    );
    const failures: string[] = [];
    const report = await this.walk(device, failures);
    clearTimeout(guard);
    await device.destroy();
    this.gate.close();
    for (const failure of failures) console.error(`drafts ${this.browser}: ${failure}`);
    console.log(`drafts: ${JSON.stringify(report)}`);
    const row: Row = {
      browser: this.browser,
      scale,
      subject: "embedded",
      workload: "drafts",
      phase: "once",
      ops: report.writes.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.drafts.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(
        path,
        JSON.stringify(
          {
            browser: this.browser,
            rows: [row],
            scale,
            report,
            check: { pass: failures.length === 0, failures },
          },
          null,
          2,
        ),
      );
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  private async walk(device: BrowserReplica, failures: string[]): Promise<Report> {
    const { settleMs } = this.setting;
    await device.open(true);
    const opened = idOf(await device.mutation(WRITE, { slug: this.opened, title: TITLE }));
    await this.hosted.mutation(WRITE, { slug: `drafts-${this.tag}-other`, title: "Other 0" });
    const others = [await this.hostedId(`drafts-${this.tag}-other`)];
    for (let n = 1; n < OTHERS; n += 1) {
      const slug = `drafts-${this.tag}-other-${n}`;
      await this.hosted.mutation(WRITE, { slug, title: `Other ${n}` });
      others.push(await this.hostedId(slug));
    }
    const block = idOf({
      _id: await device.mutation(INSERT, {
        documentId: opened,
        after: null,
        parent: null,
        ...KIND,
        text: "",
      }),
    });
    const row = device.page.locator(`.documentRowSelect[title="${TITLE}"]`);
    await row.click({ timeout: settleMs });
    await device.page
      .locator("[data-block] [contenteditable]")
      .first()
      .waitFor({ timeout: settleMs });
    await device.idle();
    const held = await this.rows((name, args) => device.query(name, args), opened);
    const listed = asList(
      await device.query(LIST, { paginationOpts: { numItems: 64, cursor: null } }),
    ).map(Object);

    await device.hint(false);
    await device.link(false);
    this.gate.lower();
    await device.reach(({ replication }) => replication.status !== "online");
    const stored = await this.rows((name, args) => device.query(name, args), opened);
    const offlineListed = asList(
      await device.query(LIST, { paginationOpts: { numItems: 64, cursor: null } }),
    ).map(Object);
    const doomed = offlineListed.find(
      ({ slug }) =>
        typeof slug === "string" && slug.startsWith(`drafts-${this.tag}-`) && slug !== this.opened,
    );
    if (doomed === undefined) throw new Error("drafts: the store lists no other document");
    const removed = idOf(doomed);
    const removedHosted = await this.hostedId(String(doomed.slug));
    const unstored = listed.find(
      ({ slug }) => slug !== undefined && !offlineListed.some((row) => row.slug === slug),
    );
    const unheldHosted =
      unstored === undefined ? undefined : await this.hostedId(String(unstored.slug));

    const blocks = { id: opened, paginationOpts: PAGE };
    const writes: Write[] = [];
    const attempt = async (name: string, write: () => Promise<unknown>): Promise<void> => {
      const outcome = await write().then(
        () => "committed",
        (error: unknown) => DraftsCheck.refusal(error),
      );
      writes.push({ name, outcome });
      if (outcome !== "committed") failures.push(`offline ${name} ended ${outcome}`);
    };
    await attempt("title typed", async () => {
      const input = device.page.getByLabel("Document title");
      await input.click();
      await input.press("End");
      await input.pressSequentially(" edited");
      await device.until(READ, { id: opened }, (row) => titleOf(row) === `${TITLE} edited`);
    });
    await attempt("title edited", () => device.mutation(EDIT_TITLE, { id: opened, next: EDITED }));
    await attempt("block typed", async () => {
      await device.page.locator("[data-block] [contenteditable]").first().click();
      await device.page.keyboard.type(TYPED);
      await device.until(BLOCKS, blocks, (page) => texts(page).join("|") === TYPED);
    });
    await attempt("block written", () =>
      device.mutation(EDIT, { id: block, content: { text: WRITTEN, marks: [] } }),
    );
    for (let like = 0; like < LIKED; like += 1)
      await attempt("liked", () => device.mutation(LIKES, { id: opened, delta: 1 }));
    await attempt("tagged", () =>
      device.mutation(TAGS, { id: opened, tag: "offline", present: true }),
    );
    await attempt("saved", () => device.mutation(SAVE, { id: opened }));
    await attempt("deleted", () => device.mutation(DELETE, { id: removed }));
    const unheldDelete =
      unstored === undefined
        ? "none"
        : await device.mutation(DELETE, { id: idOf(unstored) }).then(
            () => "committed",
            (error: unknown) => DraftsCheck.refusal(error),
          );

    const reads: Read[] = [];
    const read = async (name: string, reference: Query, args: Record<string, Value>) => {
      reads.push(await this.read(device, name, reference, args));
    };
    await read("documents:list", LIST, { paginationOpts: PAGE });
    await read("documents:read", READ, { id: opened });
    await read("documents:search", SEARCH, { query: TITLE, paginationOpts: PAGE });
    await read("documents:outline", OUTLINE, { id: opened });
    await read("documents:blocks", BLOCKS, blocks);
    await read("documents:block", BLOCK, { id: block });
    await read("meta:get", META, { id: opened });
    await read("review:get", REVIEW, { id: opened });
    await read("files:list", FILES, { documentId: opened });
    await read("files:resolve", RESOLVE, { token: "absent" });
    await read("rev:list", REVISIONS, { id: opened, paginationOpts: PAGE });
    await read("never opened documents:blocks", BLOCKS, {
      id: others[0] ?? opened,
      paginationOpts: PAGE,
    });
    await read("never opened meta:get", META, { id: others[0] ?? opened });
    await read("never opened review:get", REVIEW, { id: others[0] ?? opened });
    for (const { name, outcome } of reads)
      if (outcome === "pending" && !name.startsWith("never opened"))
        failures.push(`offline ${name} went pending`);
    const shown = await this.rows((name, args) => device.query(name, args), opened);
    if (shown.listed !== stored.listed - 1)
      failures.push(`offline the list holds ${shown.listed}, not ${stored.listed - 1}`);
    const shownTitle = titleOf(await device.query(READ, { id: opened }));
    const shownText = texts(await device.query(BLOCKS, blocks)).join("|");
    if (shownTitle !== EDITED) failures.push(`offline title: ${shownTitle}`);
    if (shownText !== WRITTEN) failures.push(`offline blocks: ${shownText}`);

    await device.link(true);
    await device.hint(true);
    this.gate.raise();
    this.gate.release();
    await device.idle();
    const ask = (name: Query, args: Record<string, Value>) => this.hosted.query(name, args);
    const hosted = await this.hostedId(this.opened);
    const placed = { id: hosted, paginationOpts: PAGE };
    await Promise.all([
      this.reached(READ, { id: hosted }, (row) => titleOf(row) === shownTitle),
      this.reached(BLOCKS, placed, (page) => texts(page).join("|") === shownText),
      this.reached(META, { id: hosted }, (row) => Object(row).likes === LIKED),
    ]);
    const deployment = await this.rows(ask, hosted);
    const device_ = await this.rows((name, args) => device.query(name, args), opened);
    const deployedTitle = titleOf(await this.hosted.query(READ, { id: hosted }));
    const deployedText = texts(await this.hosted.query(BLOCKS, placed)).join("|");
    const likes: unknown = Object(await this.hosted.query(META, { id: hosted })).likes;
    const deployedLikes = typeof likes === "number" ? likes : undefined;
    if (deployedTitle !== shownTitle)
      failures.push(`the deployment's title ${deployedTitle}, the device's ${shownTitle}`);
    if (deployedText !== WRITTEN) failures.push(`the deployment's blocks: ${deployedText}`);
    if (deployedLikes !== LIKED) failures.push(`the deployment counts ${deployedLikes} likes`);
    await this.reached(READ, { id: removedHosted }, (row) => asList(row).length === 0);
    const unheldGone =
      unheldHosted === undefined
        ? undefined
        : asList(await this.hosted.query(READ, { id: unheldHosted })).length === 0;
    if (unheldDelete === "committed" && unheldGone !== true)
      failures.push(`a delete the device committed left ${unheldHosted} on the deployment`);
    if (asList(await this.hosted.query(READ, { id: removedHosted })).length !== 0)
      failures.push(`the deployment still holds the deleted ${removedHosted}`);
    if (JSON.stringify(deployment) !== JSON.stringify(device_))
      failures.push(
        `the device holds ${JSON.stringify(device_)}, the deployment ${JSON.stringify(deployment)}`,
      );
    const thrown = device.thrown.filter((line) => !EXPECTED.test(line));
    if (thrown.length > 0) failures.push(`the page threw or logged: ${thrown.join(" | ")}`);
    const page = asList(await this.hosted.query(LIST, { paginationOpts: PAGE }));
    const projected = page.map((row) => {
      const { _id, slug, title, updatedAt } = Object(row);
      return { _id, slug, title, updatedAt };
    });
    return {
      listBytes: {
        rows: page.length,
        whole: JSON.stringify(page).length,
        projected: JSON.stringify(projected).length,
      },
      held,
      stored,
      unheld: { outcome: unheldDelete, gone: unheldGone },
      writes,
      reads,
      shown,
      shownTitle,
      shownText,
      deployment,
      deployedTitle,
      deployedText,
      deployedLikes,
      device: device_,
      thrown,
    };
  }

  private async rows(
    ask: (name: Query, args: Record<string, Value>) => Promise<unknown>,
    opened: string,
  ): Promise<Rows> {
    const paged = { numItems: 64, cursor: null };
    const listed = asList(await ask(LIST, { paginationOpts: paged })).length;
    const blocks = asList(await ask(BLOCKS, { id: opened, paginationOpts: paged })).length;
    const metas = (await ask(META, { id: opened })) === null ? 0 : 1;
    return { listed, blocks, metas };
  }

  private async read(
    device: BrowserReplica,
    name: string,
    reference: Query,
    args: Record<string, Value>,
  ): Promise<Read> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const late = new Promise<Read>((resolve) => {
      timer = setTimeout(
        () => resolve({ name, outcome: "loading", rows: undefined }),
        this.setting.settleMs,
      );
    });
    const answered = device.query(reference, args).then(
      (answer): Read => ({
        name,
        outcome: answer === null ? "null" : "answered",
        rows:
          Array.isArray(answer) || Array.isArray(Object(answer).page)
            ? asList(answer).length
            : undefined,
      }),
      (error: unknown): Read => ({ name, outcome: DraftsCheck.refusal(error), rows: undefined }),
    );
    const read = await Promise.race([answered, late]);
    clearTimeout(timer);
    return read;
  }

  /** The deployment's copy once `held` takes it: {@link Settled} renders after a push answers. */
  private reached(
    reference: Query,
    args: Record<string, Value>,
    held: (answer: unknown) => boolean,
  ) {
    const live = new ConvexClient(this.demo.url);
    const { settleMs } = this.setting;
    return new Promise<void>((resolve) => {
      const done = () => {
        clearTimeout(timer);
        stop();
        void live.close();
        resolve();
      };
      const timer = setTimeout(done, settleMs);
      const stop = live.onUpdate(reference, args, (answer) => {
        if (held(answer)) done();
      });
    });
  }

  private async hostedId(slug: string): Promise<string> {
    const [row] = asList(await this.hosted.query(READ, { slug }));
    return idOf(row);
  }

  private static refusal(error: unknown): Outcome {
    const text = String(error);
    return text.includes("EMBEDDED_FIELD_PENDING") ? "pending" : text.slice(0, 200);
  }
}
