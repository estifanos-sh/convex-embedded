/**
 * Comments, a package built for Embedded: the comments on a page of a space, each anchored to the
 * page or one of its blocks, by any member of the space, sealed to its members in a private one,
 * with reactions that add up across devices. It serves an application whose `pages` live in
 * `spaces` and hold `blocks`.
 *
 * It installs as Convex's "re-mounting an API" pattern with one addition, its table. The installer
 * names the table in its own schema (`comments: comments.table`), so no two packages collide, and
 * mounts the functions on its own `replicated` builders (`comments.mount(replicated, access)`), so
 * to Embedded they are the application's own: a write or rerun crosses into `components.embedded`
 * once and into no other component (docs/spec/runtime/bundler.yaml, Sandboxed). Who may read or
 * write is the application's to say.
 */
import {
  paginationOptsValidator,
  paginationResultValidator,
  type GenericDatabaseReader,
} from "convex/server";
import { ConvexError, v, type GenericId } from "convex/values";
import {
  defineEmbeddedSchema,
  replicatedTable,
  type ReplicatedDataModel,
} from "@estifanos-sh/convex-embedded/schema";
import type { EmbeddedQueryCtx, Replicated } from "@estifanos-sh/convex-embedded/server";
import { e } from "@estifanos-sh/convex-embedded/values";

const body = e.sealed(e.text(), "space");
const plain = {
  page: v.id("pages"),
  block: v.optional(v.id("blocks")),
  author: v.string(),
  name: v.string(),
  body,
};
const fields = { space: e.audience(v.id("spaces")), ...plain, reactions: e.count() };
const table = replicatedTable(fields).index("by_page", ["page"]);
/** The table's shape, read from a schema of it under a name of the package's own. */
const own = defineEmbeddedSchema({ comments: table });

/** Who may read and write comments, which the installing application says. */
export interface Access<Ctx> {
  /** The space `page` is in, or `null` once it is gone. */
  space(ctx: Ctx, page: GenericId<"pages">): Promise<GenericId<"spaces"> | null>;
  /** Refuses the caller unless they are a member of `space` of at least `role`. */
  member(ctx: Ctx, space: GenericId<"spaces">, role: "viewer" | "owner"): Promise<unknown>;
  /** The signed-in caller and the name their comments show. */
  caller(ctx: Ctx): Promise<{ user: string; name: string }>;
}

export class Comments<Name extends string> {
  constructor(readonly name: Name) {}

  /** The table the installer names {@link Comments.name} in its schema. */
  get table(): typeof table {
    return table;
  }

  /** A comment as the package's functions answer it. */
  get row() {
    return v.object({
      _id: v.id(this.name),
      _creationTime: v.number(),
      space: v.id("spaces"),
      ...plain,
      reactions: v.number(),
    });
  }

  /** The comment `id` names, refused `NOT_FOUND` once it is gone. */
  async found(db: Writes<Name>, id: GenericId<Name>): Promise<Doc<Name>> {
    const comment = await db.get(id);
    if (comment === null) throw new ConvexError({ code: "NOT_FOUND", id });
    return comment;
  }

  /** The package's functions, on the installing application's own builders. */
  mount(replicated: Replicated<Model<Name>, Model<Name>>, access: Access<Reader<Name>>) {
    const { name } = this;
    return {
      /** A page's comments, oldest first, a page at a time. */
      list: replicated.query({
        args: { page: v.id("pages"), paginationOpts: paginationOptsValidator },
        returns: paginationResultValidator(this.row),
        handler: async (ctx, { page, paginationOpts }) => {
          const space = await access.space(ctx, page);
          if (space === null) throw new ConvexError({ code: "NOT_FOUND", id: page });
          await access.member(ctx, space, "viewer");
          const db: Pick<GenericDatabaseReader<Indexed<Name>>, "query"> = ctx.db;
          return await db
            .query(name)
            .withIndex("by_page", (q) => q.eq("page", page))
            .paginate(paginationOpts);
        },
      }),

      /**
       * A comment on a page, or on one of its blocks, by the caller, which any member may write, a
       * viewer included, its body sealed in a private space.
       */
      create: replicated.mutation({
        args: {
          space: v.id("spaces"),
          page: v.id("pages"),
          block: v.optional(v.id("blocks")),
          body,
        },
        returns: v.id(name),
        handler: async (ctx, { space, page, block, body }) => {
          const db: Writes<Name> = ctx.db;
          await access.member(ctx, space, "viewer");
          const { user, name: shown } = await access.caller(ctx);
          if ((await access.space(ctx, page)) !== space)
            throw new ConvexError({ code: "NOT_FOUND", id: page });
          return await db.insert(name, {
            space,
            page,
            ...(block === undefined ? {} : { block }),
            author: user,
            name: shown,
            body,
            reactions: 0,
          });
        },
      }),

      /**
       * A comment's text as its author's editor shows it: merged with concurrent edits in a shared
       * space, sealed and decided by the head run in a private one.
       */
      edit: replicated.mutation({
        args: { id: v.id(name), body },
        returns: v.null(),
        handler: async (ctx, { id, body }) => {
          const db: Writes<Name> = ctx.db;
          const comment = await this.found(db, id);
          const { user } = await access.caller(ctx);
          if (comment.author !== user) throw new ConvexError({ code: "FORBIDDEN", id });
          await db.patch(id, { body });
          return null;
        },
      }),

      /**
       * Adds `delta` to a comment's reactions. The count is written as a plain value; the engine
       * authors the difference, so reactions from every device add up rather than overwrite.
       */
      react: replicated.mutation({
        args: { id: v.id(name), delta: v.union(v.literal(1), v.literal(-1)) },
        returns: v.null(),
        handler: async (ctx, { id, delta }) => {
          const db: Writes<Name> = ctx.db;
          const comment = await this.found(db, id);
          await access.member(ctx, comment.space, "viewer");
          await db.patch(id, { reactions: comment.reactions + delta });
          return null;
        },
      }),

      /** Deletes a comment, which its author or an owner of its space may. */
      remove: replicated.mutation({
        args: { id: v.id(name) },
        returns: v.null(),
        handler: async (ctx, { id }) => {
          const db: Writes<Name> = ctx.db;
          const comment = await db.get(id);
          if (comment === null) return null;
          const { user } = await access.caller(ctx);
          await access.member(ctx, comment.space, comment.author === user ? "viewer" : "owner");
          await db.delete(id);
          return null;
        },
      }),
    };
  }
}

type Info = ReplicatedDataModel<typeof own>["comments"];
type Fields = Omit<Info["document"], "_id" | "_creationTime">;
type Doc<Name extends string> = Fields & { _id: GenericId<Name>; _creationTime: number };

/** The package's table under the name its installer gives it. */
type Model<Name extends string> = {
  [Table in Name]: Omit<Info, "document"> & { document: Doc<Name> };
};

/** The same table under any name, which reads its index by field without naming the table. */
type Indexed<Name extends string> = Record<
  string,
  Omit<Info, "document"> & { document: Doc<Name> }
>;

type Reader<Name extends string> = Pick<EmbeddedQueryCtx<Model<Name>>, "auth" | "db" | "runQuery">;

/** The writes the package makes of its table. */
interface Writes<Name extends string> {
  get(id: GenericId<Name>): Promise<Doc<Name> | null>;
  insert(table: Name, value: Fields): Promise<GenericId<Name>>;
  patch(id: GenericId<Name>, value: Partial<Fields>): Promise<void>;
  delete(id: GenericId<Name>): Promise<void>;
}
