import { v } from "convex/values";

import { hostedError } from "../lib/error";
import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { Writer as Codec } from "../lib/writer";
import { Writer } from "../sequence/id";
import { api } from "./_generated/api";
import { Meter } from "./meter";
import { type PageInput, Pages, pageValidator, registeredValidator, scopeValidator } from "./pages";
import { Pass } from "./pass";
import { pinAnswerValidator, pinValidator, renderedRowsValidator } from "./sequenced/answers";
import { Bytes } from "./sequenced/bytes";
import { Capabilities } from "./sequenced/capabilities";
import { Fields } from "./sequenced/fields";
import { type IdFields, idFieldsValidator, Lineage } from "./sequenced/lineage";
import { Manifests } from "./sequenced/manifests";
import { Opening } from "./sequenced/opening";
import { Owed } from "./sequenced/owed";
import { Pins } from "./sequenced/pins";
import { Rendered, type Shown } from "./sequenced/rendered";
import { Replicas } from "./sequenced/replicas";
import { Retired } from "./sequenced/retired";
import type { Lazy } from "./sequenced/rope";
import { Secret } from "./sequenced/secret";
import { handlesValidator } from "./sequenced/handles";
import { Store } from "./sequenced/store";
import { Texts } from "./sequenced/texts";
import { Stamp } from "./stamp";
import { type Doc, type Id, mutation, query, type QueryCtx } from "./server";
import type { Carried, Disclose } from "../../../../docs/spec/fields/feeds.yaml";
import type { Absent, Returned } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Component } from "../../../../docs/engineering/size.yaml";
import type { Retired as RetiredLaw } from "../../../../docs/spec/fields/pins.yaml";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";
import type { Whole } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Ranged, Twice } from "../../../../docs/spec/storage/component/heads.md";
import type { Rerun } from "../../../../docs/spec/storage/component/rendered.md";
import type { Hold, Redeemed } from "../../../../docs/spec/sync/pages.yaml";
import type { Bound } from "../../../../docs/spec/mutations/admission.yaml";

/** A re-run mutation reads and writes at most this many pages. */
const MAX_PAGES = 6;

const pageDocument = v.object({
  _id: v.id("pages"),
  _creationTime: v.number(),
  ...pageValidator.fields,
});

/**
 * The pages named, each `null` when the scope does not hold it, and the deployment's era, which a
 * caller whose scope names another answers instead (`rotate`).
 */
export const read = query({
  args: { ...scopeValidator, pageIds: v.array(v.id("pages")) },
  returns: v.object({ era: v.number(), pages: v.array(v.union(pageDocument, v.null())) }),
  handler: async (ctx, { pageIds, ...scope }) => {
    await new Stamp(ctx.db).ensure();
    if (pageIds.length > MAX_PAGES)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An embedded page read names too many pages.");
    const pages = new Pages(ctx);
    return { era: await pages.era(), pages: await pages.read(scope, pageIds) };
  },
});

/** {@link Hold}, {@link Redeemed}, {@link RetiredLaw}: each group's pages, and each pin's answer. */
export const hold = mutation({
  args: {
    ...scopeValidator,
    groups: v.array(
      v.object({
        digest: v.string(),
        replaces: v.optional(v.id("pages")),
        pages: v.array(registeredValidator),
      }),
    ),
    pins: v.array(pinValidator),
  },
  returns: v.object({
    era: v.number(),
    groups: v.array(v.union(v.array(v.id("pages")), v.literal("closed"))),
    pinned: v.array(pinAnswerValidator),
  }),
  handler: async (ctx, { groups, pins, ...scope }) => {
    await Stamp.admit(ctx);
    const pages = new Pages(ctx);
    const era = await pages.era();
    if (era !== scope.era) return { era, groups: [], pinned: [] };
    const writer = Retired.writer(scope.replicaId);
    if (await new Retired(ctx.db).has(writer))
      return { era, groups: groups.map(() => "closed" as const), pinned: [] };
    const held: (Id<"pages">[] | "closed")[] = [];
    const writes: { at: number; replaces?: Id<"pages">; pages: PageInput[]; digest: string }[] = [];
    for (const { digest, replaces, pages: registered } of groups) {
      const replayed =
        replaces === undefined ? undefined : await pages.replayed(scope, replaces, digest);
      if (replayed !== undefined) {
        held.push(replayed);
        continue;
      }
      const inputs = await pages.registered(scope, replaces, registered);
      if (inputs === undefined) {
        held.push("closed");
        continue;
      }
      writes.push({
        at: held.length,
        ...(replaces === undefined ? {} : { replaces }),
        pages: inputs,
        digest,
      });
      held.push([]);
    }
    for (const { at, replaces, pages: inputs, digest } of writes)
      held[at] = await pages.write(scope, replaces, inputs, digest);
    const pinned =
      pins.length === 0
        ? []
        : await Pins.held(ctx, await Secret.open(ctx.db), writer, scope.identity, pins);
    return { era, groups: held, pinned };
  },
});

/**
 * The deployment's era alone: a span reads nothing a replica or a writer of a page writes, so
 * no device's call runs it again.
 */
export const era = query({
  args: {},
  returns: v.number(),
  handler: async (ctx) => await new Pages(ctx).era(),
});

/**
 * Applies what a replica took up of its pages' answers, in order, while the transaction holds back
 * as much as the largest one applied spent past a step's reserve, as a read tiles a page: the
 * first always, so each call moves on. How many it applied, the replica sending the rest again,
 * beside the deployment's era: none under a scope of another.
 */
export const acknowledge = mutation({
  args: {
    ...scopeValidator,
    pages: v.array(
      v.object({
        pageId: v.id("pages"),
        base: v.number(),
        changed: v.array(v.object({ table: v.string(), rowId: v.string(), hash: v.string() })),
        removed: v.array(v.object({ table: v.string(), rowId: v.string() })),
        result: v.optional(v.string()),
      }),
    ),
  },
  returns: v.object({ era: v.number(), acknowledged: v.number() }),
  handler: async (ctx, { pages, ...scope }) => {
    await Stamp.admit(ctx);
    const held = new Pages(ctx);
    const era = await held.era();
    if (era !== scope.era) return { era, acknowledged: 0 };
    const meter = new Meter(ctx);
    let most: Partial<Usage> = {};
    let acknowledged = 0;
    for (const { pageId, base, changed, removed, result } of pages) {
      if (acknowledged > 0 && !(await meter.reserve(Meter.plus(Meter.STEP, most)))) break;
      const before = await meter.used();
      await held.acknowledge(scope, pageId, base, changed, removed, result);
      most = Meter.most(most, before, await meter.used());
      acknowledged += 1;
    }
    return { era, acknowledged };
  },
});

/**
 * Closes `pageIds` in order, as many as the transaction holds room for, and answers those beside
 * the deployment's era: none under a scope of another.
 */
export const close = mutation({
  args: { ...scopeValidator, pageIds: v.array(v.id("pages")) },
  returns: v.object({ era: v.number(), closed: v.array(v.id("pages")) }),
  handler: async (ctx, { pageIds, ...scope }) => {
    await Stamp.admit(ctx);
    const held = new Pages(ctx);
    const era = await held.era();
    if (era !== scope.era) return { era, closed: [] };
    const meter = new Meter(ctx);
    let most: Partial<Usage> = {};
    const closed: Id<"pages">[] = [];
    for (const pageId of pageIds) {
      if (closed.length > 0 && !(await meter.reserve(Meter.plus(Meter.STEP, most)))) break;
      const before = await meter.used();
      await held.delete(scope, pageId);
      most = Meter.most(most, before, await meter.used());
      closed.push(pageId);
    }
    return { era, closed };
  },
});

/**
 * An operator's action after a deployment restore: every replica is answered the new era
 * and opens its pages again at the new era, and the old era's pages are collected in slices.
 */
export const rotate = mutation({
  args: {},
  returns: v.number(),
  handler: async (ctx) => {
    await Stamp.admit(ctx);
    const { from, to } = await new Pages(ctx).rotate();
    await new Pass(ctx).start({ pass: "release", selection: { era: from } });
    return to;
  },
});

/**
 * Removes a replica a cleared store left: its pages, and its pins and snapshot holds
 * (`sequencer.unpin`), in slices. It never pushes again, so nothing else would release a pin or a
 * hold that keeps a field's floor; its mark refuses what a hold or push of it commits after
 * ({@link RetiredLaw}). A replica bound to another identity is left as it is ({@link Bound}).
 */
export const remove = mutation({
  args: {
    identity: v.optional(v.string()),
    replicaId: v.string(),
    handles: v.optional(handlesValidator),
  },
  returns: v.null(),
  handler: async (ctx, { handles, ...selection }) => {
    await Stamp.admit(ctx);
    await new Owed(ctx, handles).check();
    const writer = Retired.writer(selection.replicaId);
    const admitted = await Replicas.row(ctx.db, writer);
    if (admitted !== null && admitted.identity !== selection.identity) return null;
    await Retired.write(ctx.db, writer);
    await new Pass(ctx).start({ pass: "release", selection });
    await ctx.scheduler.runAfter(0, api.sequencer.unpin, {
      replicaId: selection.replicaId,
      ...(handles === undefined ? {} : { handles }),
    });
    return null;
  },
});

/**
 * The collaborative fields of `rows` as a hosted read renders them, beside `read`
 * ({@link Component}): each row's lineage, and each field's `fieldRef` with, for each field `built` names, its head's seq, its value and the
 * capability for `identity` a page that reads it discloses ({@link Disclose}), `returned` without
 * its value ({@link Returned}). A field it does not build answers its seq only while it stands
 * at 0, its kind's empty value, which discloses nothing the schema does not; once it has started it answers its `fieldRef` alone, a manifest. A
 * required field with no head yet stands at seq 0, and has a capability once the deployment holds a
 * secret, which the first field to start makes; an optional one no write has started is absent, and
 * left out ({@link Absent}). A row reads the heads of the fields it shows and, for those it does
 * not, its manifests ({@link Ranged}), so a page reruns when a field it shows moves or any field
 * of the row starts or goes, never when one it does not show moves ({@link Rerun}), a row an
 * earlier render answered only what its `fields` show ({@link Twice}); and for a page read's
 * replica (`carry`) each built field's open ({@link Carried}). It
 * renders the rows in waves ({@link Grown}), a wave's rows and a row's fields together, and
 * answers the prefix it took: past the first, it stops once the transaction cannot hold back its
 * costliest row so far (`short`, Convex's text for the limit that row would cross), or before the row
 * that would carry its result past Convex's limit on a function's result ({@link Whole}), where
 * its caller asks again from there.
 */
export const render = query({
  args: {
    rows: renderedRowsValidator,
    built: v.array(v.string()),
    outlined: v.optional(v.array(v.string())),
    returned: v.optional(v.array(v.string())),
    identity: v.optional(v.string()),
    carry: v.optional(v.object({ writer: v.bytes(), ids: idFieldsValidator })),
  },
  returns: v.object({
    rows: v.array(
      v.object({
        lineage: v.string(),
        fields: v.array(
          v.object({
            field: v.string(),
            ref: v.string(),
            seq: v.optional(v.number()),
            cap: v.optional(v.string()),
            value: v.optional(v.any()),
            /** {@link Carried} */
            opened: v.optional(v.bytes()),
            lazy: v.optional(v.array(v.object({ at: v.string(), list: v.boolean() }))),
          }),
        ),
      }),
    ),
    short: v.optional(v.string()),
    used: v.record(v.string(), v.number()),
  }),
  handler: async (ctx, { rows, built, outlined, returned, identity, carry }) => {
    const meter = new Meter(ctx);
    const [, secret, first] = await Promise.all([
      new Stamp(ctx.db).ensure(),
      Secret.find(ctx.db),
      meter.metrics(),
    ]);
    const rendered = new Rendered(ctx.db);
    const heads = new Fields(ctx.db);
    const lineages = new Lineage(ctx.db);
    const capabilities = secret === undefined ? undefined : new Capabilities(secret);
    const builds = new Set(built);
    const outlines = new Set(outlined);
    const shows = new Set([...built, ...(returned ?? [])]);
    const opener =
      carry === undefined || capabilities === undefined
        ? undefined
        : { hex: new Writer(Bytes.of(carry.writer)).hex, ids: carry.ids };
    const manifested = new Manifests(ctx.db);
    const shownRow = async ({ table, rowId, fields, lineage: ranged }: (typeof rows)[number]) => {
      const unshown = fields.some(({ field }) => !shows.has(field));
      const [found, manifests] = await Promise.all([
        ranged === undefined && !unshown
          ? heads.named(table, rowId)
          : heads.each(
              table,
              rowId,
              fields.flatMap(({ field }) => (shows.has(field) ? [field] : [])),
            ),
        unshown ? manifested.named(table, rowId) : new Map<string, Doc<"manifests">>(),
      ]);
      const kept = [...found.values(), ...manifests.values()][0];
      const lineage =
        ranged ??
        (kept === undefined
          ? ((await lineages.of([{ table, id: rowId }]))[0] ?? rowId)
          : (kept.lineage ?? rowId));
      const capped = (ref: string, seq: number) =>
        capabilities === undefined ? {} : { cap: capabilities.cap(identity, ref, seq) };
      const shown = (
        await Promise.all(
          fields.map(async ({ field, kind, optional }) => {
            if (!shows.has(field)) {
              const manifest = manifests.get(field);
              if (manifest?.started === true) return { entry: { field, ref: manifest.field } };
              if (manifest === undefined && optional === true) return undefined;
              const ref = manifest?.field ?? Lineage.ref(table, lineage, field);
              return { entry: { field, ref, seq: 0, ...capped(ref, 0) } };
            }
            const head = found.get(field);
            const started = head !== undefined && head.seq > 0;
            const store =
              head === undefined
                ? undefined
                : new Store(ctx.db, head.field, "", head.seq, undefined, Store.carried(head));
            const text = Texts.of(kind) !== undefined;
            const read:
              | { ref: string; seq: number; value?: Shown["value"]; lazy?: readonly Lazy[] }
              | undefined =
              head === undefined ||
              store === undefined ||
              (text ? head.roots === undefined : head.rendered === undefined)
                ? undefined
                : !builds.has(field)
                  ? { ref: head.field, seq: head.seq }
                  : text
                    ? await Texts.shown(ctx.db, head, store)
                    : outlines.has(field)
                      ? await rendered.outline(head, kind)
                      : await rendered.shown(head);
            if (optional === true && !started && read === undefined) return undefined;
            const ref = read?.ref ?? Lineage.ref(table, lineage, field);
            const seq = read?.seq ?? 0;
            return {
              entry: {
                field,
                ref,
                seq,
                ...capped(ref, seq),
                ...(read?.value === undefined || !builds.has(field) ? {} : { value: read.value }),
                ...(read?.lazy === undefined ? {} : { lazy: [...read.lazy] }),
              },
              carry:
                read === undefined || seq === 0 || head === undefined
                  ? undefined
                  : { read: read.lazy === undefined ? read : { ref, seq }, head, store },
            };
          }),
        )
      ).filter((field) => field !== undefined);
      return { lineage, shown };
    };
    const answered = [];
    let most: Partial<Usage> = {};
    let widest = 0;
    let metrics = first;
    const empty = DocumentSize.value({ rows: [], used: Meter.usage(metrics) });
    let bytes = empty;
    let at = 0;
    while (at < rows.length) {
      const before = Meter.usage(metrics);
      const room = Math.max(
        1,
        Math.floor((LIMITS.functionResultBytes - bytes) / Math.max(1, widest)),
      );
      const wave = rows.slice(at, at + Math.max(1, Math.min(at, Meter.many(metrics, most), room)));
      at += wave.length;
      const read = await Promise.all(wave.map(shownRow));
      const carrying = read.map(
        ({ shown }) =>
          shown.filter((field) => "carry" in field && field.carry !== undefined).length,
      );
      const opened: (ArrayBuffer | undefined)[][] = read.map(() => []);
      let next = opener === undefined ? read.length : 0;
      while (next < read.length) {
        if (carrying[next] === 0) {
          next += 1;
          continue;
        }
        const mid = await meter.metrics();
        const spent = Meter.most(most, before, Meter.usage(mid));
        let reserved = 0;
        let end = next;
        while (end < read.length) {
          reserved += carrying[end] ?? 0;
          const reserve = Meter.plus(Meter.STEP, Meter.times(PAGE, reserved));
          if (Meter.short(mid, Meter.plus(spent, reserve)) !== undefined) break;
          end += 1;
        }
        if (end === next) break;
        const taken = await Promise.all(
          read
            .slice(next, end)
            .map(({ shown }) =>
              Promise.all(
                shown.map(async (field) =>
                  opener === undefined ||
                  !("carry" in field) ||
                  field.carry === undefined ||
                  field.entry.cap === undefined
                    ? undefined
                    : await carried(
                        ctx,
                        opener,
                        field.carry.head,
                        field.carry.store,
                        field.carry.read,
                      ),
                ),
              ),
            ),
        );
        for (const [row, open] of taken.entries()) opened[next + row] = open;
        next = end;
      }
      metrics = await meter.metrics();
      most = Meter.most(most, before, Meter.usage(metrics));
      const short = at < rows.length ? Meter.short(metrics, most) : undefined;
      const tail =
        short === undefined
          ? 0
          : DocumentSize.value({ rows: [], short, used: Meter.usage(metrics) }) - empty;
      for (const [row, { lineage, shown }] of read.entries()) {
        const bare = { lineage, fields: shown.map(({ entry }) => entry) };
        const full = {
          lineage,
          fields: shown.map(({ entry }, field) => {
            const open = opened[row]?.[field];
            return open === undefined ? entry : { ...entry, opened: open };
          }),
        };
        const last = row === read.length - 1 ? tail : 0;
        let answer = opened[row]?.some((open) => open !== undefined) === true ? full : bare;
        let size = DocumentSize.value(answer);
        if (answer !== bare && bytes + size + last > LIMITS.functionResultBytes) {
          answer = bare;
          size = DocumentSize.value(answer);
        }
        if (answered.length > 0 && bytes + size + last > LIMITS.functionResultBytes)
          return { rows: answered, used: Meter.usage(metrics) };
        bytes += size;
        widest = Math.max(widest, size);
        answered.push(answer);
      }
      if (short !== undefined) return { rows: answered, short, used: Meter.usage(metrics) };
    }
    return { rows: answered, used: Meter.usage(metrics) };
  },
});

/** {@link Carried}: `opt(mark) root tops count(pages) page* count(named) (table id lineage)*`. */
async function carried(
  ctx: QueryCtx,
  opener: { hex: string; ids: IdFields },
  doc: Doc<"heads">,
  store: Store | undefined,
  shown: { ref: string; seq: number; value?: Shown["value"] },
): Promise<ArrayBuffer | undefined> {
  const { hex, ids } = opener;
  const page = await Opening.page(ctx.db, Opening.version(doc, hex), new Uint8Array(), store);
  if (!page.done) return undefined;
  const { value } = shown;
  const { root, tops } = Opening.rooted(doc);
  const named = await Opening.named(
    ctx.db,
    doc,
    ids,
    value === undefined ? undefined : { ...shown, value },
  );
  return Bytes.buffer(
    Codec.encode((out) => {
      out.bool(doc.mark !== undefined);
      if (doc.mark !== undefined) out.bytes(Bytes.of(doc.mark));
      out.bytes(root);
      out.bytes(tops);
      out.count(page.pages.length);
      for (const bytes of page.pages) out.bytes(Bytes.of(bytes));
      out.count(named.length);
      for (const pair of named) {
        out.str(pair.table);
        out.str(pair.id);
        out.str(pair.lineage);
      }
    }, 256),
  );
}

/** A first answer page's most: `snapshotPages` ranges, and `snapshotBytes` past one page. */
const PAGE: Partial<Usage> = {
  databaseQueries: LIMITS.snapshotPages,
  documentsRead: LIMITS.snapshotPages,
  bytesRead: LIMITS.snapshotBytes + LIMITS.documentBytes,
};

// Convex keeps this module's evaluated context for the next call it serves (convex-backend
// `AnalyzedModule::reuse_context`), so a call evaluates no module; the component keeps no module
// state, so nothing leaks between calls.
export const experimental_reuseContext = true;
