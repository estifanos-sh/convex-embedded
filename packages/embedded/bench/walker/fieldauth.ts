import { ConvexError, type Value } from "convex/values";
import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { SignIn } from "../../../../demos/notes/lib/signin";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Domain } from "../../src/lib/domain";
import { hashValue } from "../../src/lib/hash";
import { Id, Writer } from "../../src/sequence/id";
import { Frontier, Row } from "../../src/sequence/fold/row";
import { PENDING } from "../../src/sequence/fold/rows";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Author, type FieldLog } from "./fieldlog";
import type { Authorization } from "../../../../docs/spec/principles.yaml";
import type { Unplaced } from "../../../../docs/spec/fields/log.yaml";

const push = makeFunctionReference<"mutation">("embedded:push");
const pull = makeFunctionReference<"query">("embedded:pull");
const create = makeFunctionReference<"mutation">("guarded:create");
const give = makeFunctionReference<"mutation">("guarded:give");
const row = makeFunctionReference<"query">("fieldlog:row");
const control = makeFunctionReference<"query">("fieldlog:control");
const outside = makeFunctionReference<"mutation">("fieldlog:outside");
const kick = makeFunctionReference<"mutation">("fieldlog:kick");
const hold = makeFunctionReference<"mutation">("fieldlog:hold");
const release = makeFunctionReference<"mutation">("fieldlog:release");
const outsideDelete = makeFunctionReference<"mutation">("fieldlog:outsideDelete");
const RUNTIME = { schemaHash: "", moduleGraphHash: "", contractId: CURRENT_WIRE_CONTRACT_ID };
const TABLE = "notes";
const FIELD = "plain";

interface Grant {
  readonly cap: string | undefined;
  readonly upTo: bigint | undefined;
  readonly held: unknown;
  readonly refusal: string | undefined;
}

interface Tail {
  readonly rows: readonly { readonly row: ArrayBuffer }[];
}

const print = (line: string): void => {
  process.stdout.write(`${line}\n`);
};

const refusal = (error: unknown): string =>
  error instanceof ConvexError
    ? JSON.stringify(error.data)
    : error instanceof Error
      ? error.message.slice(0, 160)
      : String(error);

export class Caller {
  readonly hosted: ConvexHttpClient;
  epoch: string | null;
  partition = "";

  constructor(
    readonly url: string,
    readonly name: string,
    epoch: string | null,
  ) {
    this.hosted = new ConvexHttpClient(url);
    this.epoch = epoch;
  }

  async open(): Promise<this> {
    this.hosted.setAuth(
      await new SignIn(this.name).token(performance.timeOrigin + performance.now()),
    );
    const answer = (await this.hosted.query(pull, {
      request: { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] },
    })) as { identityKey?: string };
    this.partition = answer.identityKey ?? "";
    return this;
  }

  async grant(functionName: string, id: string): Promise<Grant> {
    try {
      const answer = (await this.hosted.query(pull, {
        request: {
          kind: "open",
          runtime: RUNTIME,
          functionName,
          args: { id },
        },
      })) as {
        pages: {
          changes?: {
            rowId: string;
            fields: Record<string, unknown>;
            caps?: { field: string; cap: string; upTo?: bigint }[];
          }[];
        }[];
      };
      const change = answer.pages
        .flatMap(({ changes }) => changes ?? [])
        .find((held) => held.rowId === id);
      const cap = change?.caps?.find(({ field }) => field === FIELD);
      return { cap: cap?.cap, upTo: cap?.upTo, held: change?.fields[FIELD], refusal: undefined };
    } catch (error) {
      return { cap: undefined, upTo: undefined, held: undefined, refusal: refusal(error) };
    }
  }

  author(id: string, { cap, upTo }: Pick<Grant, "cap" | "upTo">): Author {
    return new Author(
      this,
      id,
      cap,
      TABLE,
      FIELD,
      { kind: "text" },
      this.partition,
      upTo,
      async () => await this.grant("guarded:read", id),
    );
  }

  async feed(
    ref: string,
    cap: string | undefined,
    upTo: bigint | undefined,
  ): Promise<Tail | string> {
    try {
      const answer = (await this.hosted.query(pull, {
        request: {
          kind: "feed",
          runtime: RUNTIME,
          fields: [
            {
              field: ref,
              cursor: null,
              ...(cap === undefined ? {} : { cap }),
              ...(upTo === undefined ? {} : { upTo }),
            },
          ],
        },
      })) as { tails: Tail[] };
      return answer.tails[0] ?? "no tail";
    } catch (error) {
      return refusal(error);
    }
  }

  async seed(
    id: string,
    grant: Pick<Grant, "cap" | "upTo">,
    held?: Value,
  ): Promise<string | Grant> {
    try {
      const answer = (await this.hosted.mutation(push, {
        request: {
          kind: "open",
          runtime: RUNTIME,
          epoch: this.epoch,
          fields: [
            {
              table: TABLE,
              rowId: id,
              field: FIELD,
              ...(held === undefined ? {} : { digest: hashValue(Domain.PLAIN, held) }),
              ...(grant.cap === undefined ? {} : { cap: grant.cap }),
              ...(grant.upTo === undefined ? {} : { upTo: grant.upTo }),
            },
          ],
        },
      })) as { fields: { cap: string; upTo: bigint }[] };
      const [fresh] = answer.fields;
      return {
        cap: fresh?.cap,
        upTo: fresh?.upTo,
        held: undefined,
        refusal: undefined,
      };
    } catch (error) {
      return refusal(error);
    }
  }
}

export const inserted = (tail: Tail): string =>
  tail.rows
    .flatMap(({ row: bytes }) => Row.decode(new Uint8Array(bytes)).ops)
    .flatMap(({ form }) => (form.kind === "insert" ? [form.text] : []))
    .join("");

/** {@link Authorization}, {@link Unplaced} */
export class FieldAuth {
  readonly #alice: Caller;
  readonly #bob: Caller;

  private constructor(private readonly gate: FieldLog) {
    this.#alice = new Caller(gate.url, "alice", gate.epoch);
    this.#bob = new Caller(gate.url, "bob", gate.epoch);
  }

  static async run(this: void, gate: FieldLog): Promise<void> {
    const auth = new FieldAuth(gate);
    await auth.#alice.open();
    await auth.#bob.open();
    for (const [label, section] of [
      ["the feed", () => auth.feed()],
      ["seeding through open", () => auth.seed()],
      ["after losing access", () => auth.lost()],
      ["a page that refuses its caller", () => auth.denied()],
      ["a push with no access", () => auth.pushed()],
      ["a forged row", () => auth.forged()],
      ["a replica another identity holds", () => auth.stolen()],
      ["writes outside the builder", () => auth.outside()],
    ] as const) {
      print(`  -- ${label}`);
      try {
        await section();
      } catch (error) {
        gate.fail(
          `authorization, ${label}: ${error instanceof Error ? (error.stack ?? error.message) : String(error)}`,
        );
      }
    }
  }

  async #note(text: string): Promise<{ id: string; ref: string; author: Author; grant: Grant }> {
    const id = String(await this.#alice.hosted.mutation(create, {}));
    await this.gate.idle();
    const grant = await this.#alice.grant("guarded:read", id);
    const author = this.#alice.author(id, grant);
    const [answer] = await author.send([this.#written(author, text)]);
    this.gate.check(answer?.outcome === "merge", `alice's first write answered ${answer?.outcome}`);
    await this.gate.idle();
    const fresh = await this.#alice.grant("guarded:read", id);
    return { id, ref: Lineage.ref(TABLE, id, FIELD), author, grant: fresh };
  }

  #written(author: Author, text: string): Record<string, unknown> {
    return author.record(
      "guarded:set",
      () => ({ id: author.id, plain: text }),
      (frontier, counter, clock) =>
        author.fold.write(frontier, [author.writer, counter], [author.writer, clock], text),
      text,
    );
  }

  #refused(what: string, answer: Tail | string): void {
    this.gate.check(
      typeof answer === "string",
      `${what}: answered ${typeof answer === "string" ? answer : inserted(answer)}`,
    );
    if (typeof answer === "string") print(`    ${what}: ${answer.slice(0, 90)}`);
  }

  async feed(): Promise<void> {
    const { ref, grant } = await this.#note("alice's secret");
    const own = await this.#alice.feed(ref, grant.cap, grant.upTo);
    this.gate.check(
      typeof own !== "string" && inserted(own) === "alice's secret",
      `the holder's feed answered ${typeof own === "string" ? own : inserted(own)}`,
    );
    this.#refused("no capability", await this.#bob.feed(ref, undefined, grant.upTo));
    this.#refused("a forged capability", await this.#bob.feed(ref, "0".repeat(32), grant.upTo));
    this.#refused(
      "another identity's capability",
      await this.#bob.feed(ref, grant.cap, grant.upTo),
    );
    if (grant.upTo !== undefined)
      this.#refused("a raised bound", await this.#alice.feed(ref, grant.cap, grant.upTo + 1n));
  }

  async seed(): Promise<void> {
    const id = String(await this.#alice.hosted.mutation(create, {}));
    const ref = Lineage.ref(TABLE, id, FIELD);
    await this.#alice.hosted.mutation(outside, { id, plain: "imported" });
    await this.gate.idle();
    const before: unknown = await this.gate.hosted.query(control, { field: ref });
    const refused = await this.#bob.seed(id, { cap: undefined, upTo: undefined });
    await this.gate.idle();
    const after: unknown = await this.gate.hosted.query(control, { field: ref });
    this.gate.check(
      typeof refused === "string" && before === null && after === null,
      `bob seeded alice's field with no capability (${JSON.stringify(after)})`,
    );
    const grant = await this.#alice.grant("guarded:read", id);
    const forged = await this.#bob.seed(id, grant, "imported");
    await this.gate.idle();
    this.gate.check(
      typeof forged === "string" &&
        (await this.gate.hosted.query(control, { field: ref })) === null,
      "bob seeded alice's field with her capability",
    );
    const elsewhere = await this.#alice.seed(id, grant, "not what the row holds");
    await this.gate.idle();
    this.gate.check(
      typeof elsewhere !== "string" &&
        elsewhere.cap === undefined &&
        (await this.gate.hosted.query(control, { field: ref })) === null,
      "an open naming a value its device does not hold seeded or re-granted",
    );
    const held = await this.#alice.seed(id, grant, "imported");
    await this.gate.idle();
    if (typeof held === "string") {
      this.gate.fail(`alice's own open refused: ${held}`);
      return;
    }
    const tail = await this.#alice.feed(ref, held.cap, held.upTo);
    this.gate.check(
      typeof tail !== "string" && inserted(tail) === "imported",
      `the seed's rows answered ${typeof tail === "string" ? tail : inserted(tail)}`,
    );
    const again = await this.#alice.seed(id, grant, "imported");
    this.gate.check(
      typeof again !== "string" && again.cap !== undefined,
      `a second device's open of the field a seed started answered ${typeof again === "string" ? again : "no capability"}`,
    );
  }

  async lost(): Promise<void> {
    const { id, ref, grant } = await this.#note("before");
    const carol = await new Caller(this.gate.url, "carol", this.gate.epoch).open();
    await this.#alice.hosted.mutation(give, { id, to: "carol" });
    await this.gate.idle();
    const now = await carol.grant("guarded:read", id);
    const author = carol.author(id, now);
    await author.catchUp();
    const [answer] = await author.send([
      author.record(
        "guarded:set",
        () => ({ id, plain: "before, then carol's secret" }),
        (frontier, counter, clock) =>
          author.fold.write(
            frontier,
            [author.writer, counter],
            [author.writer, clock],
            "before, then carol's secret",
          ),
        "before, then carol's secret",
      ),
    ]);
    this.gate.check(answer?.outcome === "merge", `carol's write answered ${answer?.outcome}`);
    await this.gate.idle();
    const again = await this.#alice.grant("guarded:read", id);
    this.gate.check(again.cap === undefined, "a page refusing alice still handed her a capability");
    const stale = await this.#alice.feed(ref, grant.cap, grant.upTo);
    const read = typeof stale === "string" ? stale : inserted(stale);
    this.gate.check(
      !read.includes("secret"),
      `alice's old capability read what came after she lost access: ${read}`,
    );
    print(`    alice's old capability answers: ${read.slice(0, 60)}`);
  }

  async denied(): Promise<void> {
    const { id } = await this.#note("alice's secret");
    for (const name of ["guarded:read", "guarded:hidden"]) {
      const { cap, held, refusal: why } = await this.#bob.grant(name, id);
      this.gate.check(cap === undefined, `${name} handed bob a capability`);
      this.gate.check(held === undefined, `${name} handed bob the field: ${String(held)}`);
      print(`    ${name}: ${why ?? "answered"}, holds ${String(held)}`);
    }
  }

  async pushed(): Promise<void> {
    const { id, ref, grant } = await this.#note("alice's text");
    const bob = this.#bob.author(id, { cap: undefined, upTo: undefined });
    const [denied] = await bob.send([this.#written(bob, "bob's text")]);
    this.gate.check(
      denied?.outcome === "rejected",
      `bob's write of alice's row answered ${denied?.outcome}`,
    );
    await this.gate.idle();
    const after = (await this.gate.hosted.query(row, { id })) as { plain?: string } | null;
    this.gate.check(after?.plain === "alice's text", `bob's refused write left ${after?.plain}`);
    const fresh = String(await this.#alice.hosted.mutation(create, {}));
    const freshRef = Lineage.ref(TABLE, fresh, FIELD);
    const mine = String(await this.#bob.hosted.mutation(create, {}));
    const own = this.#bob.author(mine, { cap: undefined, upTo: undefined });
    const record = this.#written(own, "bob's own");
    const fields = record.fields as Record<string, unknown>[];
    const stray = (rowId: string): Record<string, unknown> => ({
      table: TABLE,
      rowId,
      field: FIELD,
      row: new Row(own.writer, own.counter, PENDING, new Frontier(), []).encode().slice().buffer,
      digest: hashValue(Domain.PLAIN, ""),
    });
    const [answer] = await own.send([{ ...record, fields: [...fields, stray(fresh)] }]);
    print(`    a record carrying a row of alice's untouched field answered ${answer?.outcome}`);
    await this.gate.idle();
    this.gate.check(
      (await this.gate.hosted.query(control, { field: freshRef })) === null,
      "a record bob's handler did not write started alice's field",
    );
    const mineAgain = this.#written(own, "bob's own, again");
    const [second] = await own.send([
      {
        ...mineAgain,
        fields: [...(mineAgain.fields as Record<string, unknown>[]), stray(id)],
      },
    ]);
    print(`    a record carrying a row of alice's started field answered ${second?.outcome}`);
    await this.gate.idle();
    const opened = await this.#alice.grant("guarded:read", id);
    const tail = await this.#alice.feed(ref, opened.cap, opened.upTo);
    this.gate.check(
      typeof tail !== "string" &&
        tail.rows.every(
          ({ row: bytes }) => Row.decode(new Uint8Array(bytes)).writer.hex !== own.writer.hex,
        ),
      "bob's handler wrote nothing of alice's field, yet a row of his stands in its log",
    );
    this.gate.check(grant.cap !== undefined, "alice was handed no capability");
  }

  #with(
    author: Author,
    value: Value,
    functionName: string,
    row: (counter: number, clock: number) => Row,
    minted = 0,
  ): Record<string, unknown> {
    let built: Row | undefined;
    const record = author.record(
      functionName,
      () => ({ id: author.id, plain: value }),
      (_frontier, counter, clock) => {
        built = row(counter, clock);
        return [];
      },
      value,
    );
    const [field] = record.fields as Record<string, unknown>[];
    return {
      ...record,
      minted,
      fields: [
        {
          ...field,
          row: built?.encode().slice().buffer,
          digest: hashValue(Domain.PLAIN, value),
        },
      ],
    };
  }

  async forged(): Promise<void> {
    const dave = await new Caller(this.gate.url, "dave", this.gate.epoch).open();
    const note = async () => {
      const id = String(await dave.hosted.mutation(create, {}));
      await this.gate.idle();
      const grant = await dave.grant("guarded:read", id);
      return dave.author(id, grant);
    };
    const victim = new Writer(new Uint8Array(17).fill(0x01));
    {
      const author = await note();
      const record = this.#with(
        author,
        "",
        "guarded:short",
        (counter) =>
          new Row(author.writer, counter, PENDING, new Frontier([[victim, 1_000_000]]), []),
      );
      const [answer] = await author.send([record]);
      this.gate.check(
        answer?.outcome === "rejected",
        `a frontier naming a row no log holds answered ${answer?.outcome}`,
      );
      print(
        `    a frontier naming a row no log holds: ${answer?.outcome} ${JSON.stringify(answer?.error ?? {}).slice(0, 80)}`,
      );
    }
    {
      const author = await note();
      const record = this.#with(
        author,
        "fine",
        "guarded:short",
        (counter, clock) =>
          new Row(author.writer, counter, PENDING, new Frontier(), [
            {
              path: [],
              form: {
                kind: "insert",
                left: undefined,
                right: undefined,
                side: "right",
                first: new Id(author.writer, clock),
                text: "evil",
              },
            },
          ]),
        4,
      );
      const [answer] = await author.send([record]);
      await this.gate.idle();
      const held = (await this.gate.hosted.query(row, { id: author.id })) as {
        plain?: string;
      } | null;
      this.gate.check(
        held?.plain === "fine",
        `a row whose ops differ from its digest rendered ${held?.plain} (${answer?.outcome})`,
      );
      print(
        `    a row writing what its handler refuses: ${answer?.outcome}, the row holds ${held?.plain}`,
      );
    }
    {
      const author = await note();
      const unknown = new Id(victim, 5);
      const record = this.#with(
        author,
        "fine",
        "guarded:short",
        (counter) =>
          new Row(author.writer, counter, PENDING, new Frontier(), [
            { path: [], form: { kind: "delete", first: unknown, last: unknown } },
          ]),
      );
      const [answer] = await author.send([record]);
      this.gate.check(
        answer?.outcome === "head",
        `a row naming an unknown id answered ${answer?.outcome}`,
      );
      await this.gate.idle();
      const held = (await this.gate.hosted.query(row, { id: author.id })) as {
        plain?: string;
      } | null;
      this.gate.check(
        held?.plain === "fine",
        `a row naming an unknown id rendered ${held?.plain}, not what its handler wrote`,
      );
      await author.catchUp();
      this.gate.check(
        author.text === "fine",
        `a row naming an unknown id left the field at "${author.text}", not its Head's write`,
      );
      print(`    a row naming an unknown id: ${answer?.outcome}, the row holds "${held?.plain}"`);
    }
  }

  async stolen(): Promise<void> {
    const { author } = await this.#note("alice's text");
    const answer = (await this.#bob.hosted.mutation(push, {
      request: {
        kind: "batch",
        deployment: this.gate.url,
        epoch: this.gate.epoch,
        partition: this.#bob.partition,
        replicaId: author.replicaId,
        replicaRoot: author.replicaId,
        runtime: RUNTIME,
        acked: -1,
        records: [
          this.#written(this.#bob.author(author.id, { cap: undefined, upTo: undefined }), "x"),
        ],
      },
    })) as { answers: { outcome: string; fields?: unknown[] }[] };
    this.gate.check(
      answer.answers[0]?.outcome === "unbound",
      `bob pushing as alice's replica answered ${answer.answers[0]?.outcome}`,
    );
  }

  async outside(): Promise<void> {
    {
      const { id, author } = await this.#note("from the log");
      await author.catchUp();
      await this.gate.hosted.mutation(outside, { id, plain: "from outside" });
      await this.gate.idle();
      const [answer] = await author.send([
        author.edits([{ path: [], change: { kind: "insert", rank: 0, text: "typed " } }]),
      ]);
      print(`    a device's edit after an outside write of its field: ${answer?.outcome}`);
      await this.gate.idle();
      const held = (await this.gate.hosted.query(row, { id })) as { plain?: string } | null;
      await author.catchUp();
      this.gate.check(
        held?.plain === author.text,
        `after an outside write the row holds ${held?.plain}, the state ${author.text}`,
      );
      this.gate.check(
        !(await this.gate.behind(author)),
        "after an outside write a row waits in the log past the field's cursor",
      );
      const standing: unknown = await this.gate.hosted.query(control, { field: author.ref });
      this.gate.check(
        (standing as { failure?: unknown } | null)?.failure === undefined,
        `an outside write wedged its field: ${JSON.stringify(standing)}`,
      );
      this.gate.check(
        held?.plain?.includes("from outside") === true,
        `the outside write did not stand: ${held?.plain}`,
      );
    }
    {
      const { id, author } = await this.#note("kicked after an outside write");
      await this.gate.hosted.mutation(outside, { id, plain: "from outside, kicked" });
      await this.gate.hosted.mutation(kick, {
        table: TABLE,
        rowId: id,
        field: FIELD,
        ref: author.ref,
      });
      await this.gate.idle();
      this.gate.check(
        !(await this.gate.behind(author)),
        "a kicked settle after an outside write left a row in the log past the field's cursor",
      );
    }
    {
      const { id, author } = await this.#note("beside a plain write");
      await author.catchUp();
      const sent = author.send([
        author.edits([{ path: [], change: { kind: "insert", rank: 0, text: "typed " } }]),
      ]);
      await this.gate.hosted.mutation(outside, { id, run: "alice" });
      await sent;
      await this.gate.idle();
      const held = (await this.gate.hosted.query(row, { id })) as {
        plain?: string;
        run?: string;
      } | null;
      await author.catchUp();
      this.gate.check(
        held?.run === "alice" && held?.plain === author.text,
        `a plain write beside a deferred push left ${JSON.stringify(held)} against ${author.text}`,
      );
    }
    for (const written of ["before the push", "a third value"]) {
      const { id, ref, author } = await this.#note("before the push");
      await author.catchUp();
      const job: unknown = await this.gate.hosted.mutation(hold, { field: ref });
      const [pushed] = await author.send([
        author.edits([{ path: [], change: { kind: "insert", rank: 0, text: "typed " } }], "alice"),
      ]);
      await this.gate.hosted.mutation(outside, { id, plain: written });
      await this.gate.hosted.mutation(release, {
        job,
        table: TABLE,
        rowId: id,
        field: FIELD,
        ref,
      });
      await this.gate.idle();
      const held = (await this.gate.hosted.query(row, { id })) as { plain?: string } | null;
      await author.catchUp();
      print(`    "${written}" between a push (${pushed?.outcome}) and its fold: "${held?.plain}"`);
      this.gate.check(
        held?.plain === written && author.text === written,
        `a plain write between a push and its fold left "${held?.plain}" against "${author.text}"`,
      );
      this.gate.check(
        !(await this.gate.behind(author)),
        "a plain write between a push and its fold left a row past the field's cursor",
      );
    }
    {
      const { id, author } = await this.#note("deleted outside");
      await author.catchUp();
      await this.gate.hosted.mutation(outsideDelete, { id });
      await this.gate.idle();
      const [answer] = await author.send([
        author.edits([{ path: [], change: { kind: "insert", rank: 0, text: "x" } }]),
      ]);
      print(`    a device's edit of a row deleted outside: ${answer?.outcome}`);
      await this.gate.idle();
      const standing: unknown = await this.gate.hosted.query(control, { field: author.ref });
      this.gate.check(
        (standing as { failure?: unknown } | null)?.failure === undefined,
        `a row deleted outside wedged its field: ${JSON.stringify(standing)}`,
      );
    }
  }
}
