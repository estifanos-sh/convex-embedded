import { replicated } from "./_embedded/comments";
import { caller, member, spaceOf } from "./lib/access";
import { comments } from "./schema";

export const experimental_reuseContext = true;

/** The comments package (`../comments`) on this application's builders, its access the spaces'. */
export const { list, create, edit, react, remove } = comments.mount(replicated, {
  space: spaceOf,
  member,
  caller,
});
