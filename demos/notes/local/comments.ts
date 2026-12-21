import { local } from "../convex/_embedded/local.js";
import { comments } from "../convex/schema.js";

/** The comments package's (`../comments`) device half on this application's `local` builders. */
export const { draft, save } = comments.mountLocal(local);
