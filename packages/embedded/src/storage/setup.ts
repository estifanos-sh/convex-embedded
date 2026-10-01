import type { ValidatorJSON } from "convex/values";

import { EmbeddedError, errorMessage, storageError } from "../lib/error";
import { record } from "../lib/record";
import { validateJson } from "../runtime/validate";
import type { StorageBackend } from "./binding";
import type { StoreSchema, StoredDoc, TableDef } from "./types";
import { setupWorkspaceSchema } from "./workspace";

export type RunnerMode = "active" | "setup";

export interface StoreSetupCandidate {
  readonly activeGeneration: number;
  readonly generation: number;
  readonly cleanupGeneration?: number;
  readonly required: boolean;
  readonly resumed: boolean;
  readonly setupComplete: boolean;
  readonly sourceSchema: StoreSchema;
  readonly deletedGenerations: readonly number[];
}

export interface CandidateStep {
  readonly done: boolean;
  readonly records: number;
}

export interface SetupOptions<R> {
  readonly remote: boolean;
  readonly schema: StoreSchema;
  /** A runner over `schema`: the active one, or a remote-free one the setup action runs on. */
  readonly runner: (spec: { mode: RunnerMode; remote: boolean; schema: StoreSchema }) => Promise<R>;
  /** The application's setup action, once the workspace holds both schemas' rows. */
  readonly action?: (runner: R) => Promise<void>;
  readonly progress?: () => void;
}

/**
 * The store's setup to the target schema: either the preparation found that schema active and
 * set the store up for it, or a candidate
 * generation is copied, checked, and cut over to it, and the generations it replaced are deleted
 * once the active runner is up. `bound` names a candidate the store may hold bound, which a
 * failure must release before the active generation is usable again.
 */
export class Setup<R> {
  private bound = false;
  private readonly deleted = new Set<number>();

  constructor(
    private readonly store: StorageBackend,
    private readonly options: SetupOptions<R>,
  ) {}

  async open(): Promise<R> {
    const { options, store } = this;
    const prepared = await this.guarded(() => this.prepare());
    if (prepared.required) await this.migrate(prepared);
    const runner = await options.runner({
      mode: "active",
      remote: options.remote,
      schema: options.schema,
    });
    for (const generation of this.deleted) {
      await this.advance(() => store.migration.delete(generation)).catch(() => undefined);
    }
    return runner;
  }

  /** Prepares the target, deleting any stale candidate the store asks to clear first. */
  private async prepare(): Promise<StoreSetupCandidate> {
    for (;;) {
      const prepared = await this.store.migration.prepare(this.options.schema);
      this.options.progress?.();
      const stale = prepared.cleanupGeneration;
      if (stale === undefined) {
        for (const past of prepared.deletedGenerations) this.deleted.add(past);
        return prepared;
      }
      await this.advance(() => this.store.migration.delete(stale));
    }
  }

  private async migrate(prepared: StoreSetupCandidate): Promise<void> {
    const { generation } = prepared;
    const { migration } = this.store;
    const { action, schema } = this.options;
    try {
      await this.guarded(async () => {
        await this.advance(() => migration.copy(generation));
        await this.advance(() => this.policy(generation));
      });
      if (!prepared.setupComplete) {
        if (action === undefined) {
          throw new EmbeddedError(
            "EMBEDDED_STORAGE",
            "The prepared store candidate requires its matching setup action; the active generation was preserved.",
          );
        }
        const workspace = setupWorkspaceSchema(prepared.sourceSchema, schema);
        await this.guarded(() => this.bind(workspace, generation));
        await action(
          await this.options.runner({ mode: "setup", remote: false, schema: workspace }),
        );
        await this.guarded(async () => {
          await migration.complete(generation);
          this.options.progress?.();
          await this.unbind();
        });
      }
      await this.guarded(async () => {
        await migration.finalize(schema, generation);
        this.options.progress?.();
        await this.bind(schema, generation);
        await this.validate(generation);
        this.options.progress?.();
        await this.unbind();
        await migration.cutover(schema, generation);
        this.options.progress?.();
        this.deleted.add(prepared.activeGeneration);
      });
    } finally {
      if (this.bound) await migration.unbind().catch(() => undefined);
    }
  }

  // A bind that fails after the store took the candidate still leaves it bound, so the release
  // is owed from the moment the bind is asked for.
  private async bind(schema: StoreSchema, generation: number): Promise<void> {
    this.bound = true;
    await this.store.migration.bind(schema, generation);
    await this.advance(() => this.store.migration.materialize(generation));
  }

  private async unbind(): Promise<void> {
    await this.store.migration.unbind();
    this.bound = false;
  }

  /** Repeats one bounded step until the store reports it `done`. */
  private async advance(step: () => Promise<CandidateStep>): Promise<void> {
    for (;;) {
      const result = await step();
      this.options.progress?.();
      if (result.done) return;
    }
  }

  private async guarded<T>(run: () => Promise<T>): Promise<T> {
    try {
      return await run();
    } catch (error) {
      throw storageError(error);
    }
  }

  /**
   * Every hydrated row and queued local-field origin must satisfy the target before cutover; an
   * origin the target cannot accept is quarantined rather than published.
   */
  private async validate(generation: number): Promise<void> {
    const { store } = this;
    const tables = new Map(this.options.schema.tables.map((table) => [table.name, table]));
    for (const table of tables.values()) {
      let cursor: string | undefined;
      do {
        const page = await store.doc.page.read({
          cursor,
          order: "asc",
          pageSize: 512,
          table: table.name,
        });
        for (const doc of page.docs)
          checkTargetDoc(table, doc, page.deviceFields?.[doc._id], generation);
        cursor = page.cursor ?? undefined;
      } while (cursor !== undefined);
    }
    for await (const entry of this.origins(generation, LOCAL_FIELD_ORIGIN)) {
      const origin = localFieldOrigin(entry.payload);
      const table = tables.get(origin.table);
      const field = table?.localFields?.find((candidate) => candidate.field === origin.field);
      const reason = `target contract does not accept ${origin.table}.${origin.field}`;
      if (table?.placement !== "replicated" || field === undefined) {
        await this.quarantine(generation, entry, reason);
        continue;
      }
      const doc = await store.doc.read(origin.table, origin.id);
      if (doc !== undefined || field.validator === undefined) continue;
      try {
        validateJson(origin.value, field.validator, `${origin.table}.${origin.field}`);
      } catch (error) {
        await this.quarantine(
          generation,
          entry,
          `${reason} without a base document: ${errorMessage(error)}`,
        );
      }
    }
  }

  /**
   * One bounded policy step, `done` once every queued mutation is classified: those the target
   * cannot accept are cut at the first incompatible one per identity.
   */
  private async policy(generation: number): Promise<CandidateStep> {
    const { policy } = this.store.migration;
    const tables = new Map(this.options.schema.tables.map((table) => [table.name, table]));
    const state = record(JSON.parse(await policy.read(generation)));
    if (state === undefined)
      throw new EmbeddedError("EMBEDDED_STORAGE", "storage queue policy state is not an object");
    if (state.done === true) return { done: true, records: 0 };
    if (state.state !== "collecting") {
      const done = await policy.write(
        generation,
        JSON.stringify({ collectComplete: true, cursor: null, thresholds: [] }),
      );
      return { done, records: 0 };
    }
    const thresholds = new Map<string, number>();
    const cursor = record(state.cursor);
    const page = originPage(
      await this.store.origin.page.read(generation, cursor && JSON.stringify(cursor), 256),
    );
    for (const entry of page.records) {
      if (
        entry.kind !== PUSH_ENVELOPE_ORIGIN ||
        (entry.flags & ORIGIN_QUARANTINED_OR_DISCARDED) !== 0
      )
        continue;
      const [text] = originTexts(entry.payload, 1, "push envelope");
      const envelope = record(JSON.parse(text ?? "")) ?? {};
      const commitSeq = envelope.commitSeq;
      if (typeof commitSeq !== "number" || !Number.isSafeInteger(commitSeq)) {
        throw new EmbeddedError(
          "EMBEDDED_STORAGE",
          "Queued mutation has no valid durable commit sequence.",
        );
      }
      if (!compatible(envelope, tables)) {
        thresholds.set(
          entry.identityKey,
          Math.min(thresholds.get(entry.identityKey) ?? commitSeq, commitSeq),
        );
      }
    }
    const done = await policy.write(
      generation,
      JSON.stringify({
        collectComplete: page.cursor === null,
        cursor: page.cursor,
        thresholds: [...thresholds].map(([identityKey, commitSeq]) => ({ commitSeq, identityKey })),
      }),
    );
    return { done, records: page.records.length };
  }

  /** The live origin records of one kind, paged through the store. */
  private async *origins(generation: number, kind: number): AsyncGenerator<OriginRecordJson> {
    let cursor: OriginPageJson["cursor"] = null;
    do {
      const page = originPage(
        await this.store.origin.page.read(
          generation,
          cursor === null ? undefined : JSON.stringify(cursor),
          512,
        ),
      );
      for (const entry of page.records) {
        if (entry.kind === kind && (entry.flags & ORIGIN_QUARANTINED_OR_DISCARDED) === 0)
          yield entry;
      }
      cursor = page.cursor;
    } while (cursor !== null);
  }

  private quarantine(generation: number, origin: OriginRecordJson, reason: string): Promise<void> {
    return this.store.migration.disposition.write({
      generation,
      identityKey: origin.identityKey,
      kind: origin.kind,
      recordKey: decodeBase64(origin.recordKey),
      migrationId: "__embedded_target_contract__",
      reason,
      discard: false,
    });
  }
}

const LOCAL_FIELD_ORIGIN = 3;
const PUSH_ENVELOPE_ORIGIN = 5;
const ORIGIN_QUARANTINED_OR_DISCARDED = 3;

interface OriginRecordJson {
  identityKey: string;
  kind: number;
  recordKey: string;
  flags: number;
  payload: string;
}
interface OriginPageJson {
  records: OriginRecordJson[];
  cursor: { identityKey: string; kind: number; recordKey: string } | null;
}

const string = (value: unknown, what: string): string => {
  if (typeof value !== "string")
    throw new EmbeddedError("EMBEDDED_STORAGE", `storage origin ${what} is not text`);
  return value;
};
const integer = (value: unknown, what: string): number => {
  if (typeof value !== "number" || !Number.isSafeInteger(value))
    throw new EmbeddedError("EMBEDDED_STORAGE", `storage origin ${what} is not an integer`);
  return value;
};

/** One origin page as the binding pages it. */
function originPage(json: string): OriginPageJson {
  const page = record(JSON.parse(json));
  if (page === undefined || !Array.isArray(page.records))
    throw new EmbeddedError("EMBEDDED_STORAGE", "storage origin page is not a page");
  const cursor = record(page.cursor);
  return {
    records: page.records.map((entry) => {
      const found = record(entry);
      if (found === undefined)
        throw new EmbeddedError("EMBEDDED_STORAGE", "storage origin record is not an object");
      return {
        identityKey: string(found.identityKey, "identity key"),
        kind: integer(found.kind, "kind"),
        recordKey: string(found.recordKey, "record key"),
        flags: integer(found.flags, "flags"),
        payload: string(found.payload, "payload"),
      };
    }),
    cursor:
      cursor === undefined
        ? null
        : {
            identityKey: string(cursor.identityKey, "cursor identity key"),
            kind: integer(cursor.kind, "cursor kind"),
            recordKey: string(cursor.recordKey, "cursor record key"),
          },
  };
}

/**
 * The texts an origin record's payload holds, in the store's record codec: each a LEB128 length
 * and its UTF-8 bytes, exactly `count` of them and nothing after.
 */
function originTexts(payload: string, count: number, what: string): string[] {
  const bytes = decodeBase64(payload);
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const malformed = () =>
    new EmbeddedError("EMBEDDED_STORAGE", `storage ${what} origin is not a record`);
  const texts: string[] = [];
  let at = 0;
  while (texts.length < count) {
    let length = 0;
    for (let shift = 0; ; shift += 7) {
      const byte = bytes[at];
      if (byte === undefined || shift > 42) throw malformed();
      at += 1;
      length += (byte & 0x7f) * 2 ** shift;
      if ((byte & 0x80) === 0) break;
    }
    if (at + length > bytes.length) throw malformed();
    try {
      texts.push(decoder.decode(bytes.subarray(at, at + length)));
    } catch {
      throw malformed();
    }
    at += length;
  }
  if (at !== bytes.length) throw malformed();
  return texts;
}

/** A queued local field write as its origin record carries it. */
function localFieldOrigin(payload: string): {
  table: string;
  id: string;
  field: string;
  value: unknown;
} {
  const [table = "", id = "", field = "", value = ""] = originTexts(payload, 4, "local field");
  return { table, id, field, value: JSON.parse(value) };
}

function compatible(
  envelope: Record<string, unknown>,
  tables: ReadonlyMap<string, TableDef>,
): boolean {
  const replicated = (value: unknown): TableDef | undefined => {
    const table = typeof value === "string" ? tables.get(value) : undefined;
    return table?.placement === "replicated" ? table : undefined;
  };
  for (const candidate of arrayObjects(envelope.afterImages)) {
    const table = replicated(candidate.table);
    if (table === undefined) return false;
    if (candidate.content === "value") {
      if (!("value" in candidate)) return false;
      if (table.document === undefined) continue;
      try {
        validateJson(candidate.value, wireDocumentValidator(table, table.document), table.name);
      } catch {
        return false;
      }
    } else if (candidate.content !== "deleted") {
      return false;
    }
  }
  for (const key of ["merge", "revisionCheckpoints", "inserts", "reads"]) {
    for (const entry of arrayObjects(envelope[key])) {
      if (replicated(entry.table) === undefined) return false;
    }
  }
  return true;
}

/** The document validator with every collaborative or local field optional: the wire omits them. */
function wireDocumentValidator(table: TableDef, document: ValidatorJSON): ValidatorJSON {
  let projected = document;
  for (const { field } of [...(table.mergeFields ?? []), ...(table.localFields ?? [])]) {
    projected = optionalValidatorPath(projected, field.split("."));
  }
  return projected;
}

function optionalValidatorPath(
  validator: ValidatorJSON,
  [head, ...tail]: readonly string[],
): ValidatorJSON {
  if (head === undefined || validator.type !== "object") return validator;
  const child = validator.value[head];
  if (child === undefined) return validator;
  const made =
    tail.length === 0
      ? { ...child, optional: true }
      : { ...child, fieldType: optionalValidatorPath(child.fieldType, tail) };
  return { ...validator, value: { ...validator.value, [head]: made } };
}

function arrayObjects(value: unknown): Array<Record<string, unknown>> {
  if (value === undefined) return [];
  if (!Array.isArray(value)) return [{}];
  return value.map((entry) => record(entry) ?? {});
}

function decodeBase64(value: string): Uint8Array {
  return Uint8Array.from(atob(value), (character) => character.charCodeAt(0));
}

function checkTargetDoc(
  table: TableDef,
  doc: StoredDoc,
  localFields: Record<string, unknown> | undefined,
  generation: number,
): void {
  const check = (value: unknown, validator: ValidatorJSON, path: string): void => {
    try {
      validateJson(value, validator, path);
    } catch (error) {
      throw targetDocError(table, doc._id, generation, errorMessage(error), error);
    }
  };
  if (table.document !== undefined) {
    const { _creationTime, _id, ...data } = doc;
    check(data, table.document, table.name);
  }
  const declared = new Map((table.localFields ?? []).map((field) => [field.field, field]));
  for (const [field, value] of Object.entries(localFields ?? {})) {
    const local = declared.get(field);
    if (local === undefined) {
      throw targetDocError(
        table,
        doc._id,
        generation,
        `${table.name}.${field} is not a declared local field`,
      );
    }
    if (local.validator !== undefined) check(value, local.validator, `${table.name}.${field}`);
  }
}

function targetDocError(
  table: TableDef,
  id: string,
  generation: number,
  detail: string,
  cause?: unknown,
): EmbeddedError {
  return new EmbeddedError(
    "EMBEDDED_STORAGE",
    `Candidate migration generation ${generation} rejected ${table.name} row ${JSON.stringify(id)}: ${detail}. ${targetDocRemedy(table, detail)}; the active generation was preserved.`,
    cause === undefined ? undefined : { cause },
  );
}

function targetDocRemedy(table: TableDef, detail: string): string {
  const merge =
    table.placement === "replicated"
      ? table.mergeFields?.find((field) => {
          const path = `${table.name}.${field.field}`;
          return detail.startsWith(path) && ["", " ", "."].includes(detail.charAt(path.length));
        })
      : undefined;
  if (merge !== undefined) {
    return `${table.name}.${merge.field} is declared a collaborative ${merge.kind} field by the target schema, and rows written before that declaration carry no value the candidate can hydrate into it. Declare it optional so those rows stay valid, or declare it as a plain field in this release and promote it to a collaborative field in a later release, once every row carries a value`;
  }
  return `Fix the ${table.placement === "replicated" ? "mutation or migration" : "setup action"} that writes ${table.name} so every hydrated row satisfies the target schema`;
}
