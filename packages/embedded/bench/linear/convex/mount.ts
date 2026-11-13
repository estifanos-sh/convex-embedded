/**
 * The component the bench's endpoints install on, imported with its call stamps: every generated
 * builder and `_settle` imports `components` from where `embedded.ts` does, so each context of the
 * bench's deployment runs `Calls.install` first.
 */
import "./calls";

export { components } from "../../../../../demos/notes/convex/_generated/api";
