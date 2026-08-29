/**
 * Public types for locally-executed functions.
 *
 * @remarks
 * The declarations live in `local/types.ts` so this file can stay what a root module is meant to
 * be: an exit from the package that nothing inside it imports. When the declarations lived here,
 * `local/internal.ts` and `runtime/client.ts` both reached back up for them, which made the
 * entrypoint load-bearing and the boundary it describes fictional.
 *
 * @packageDocumentation
 */
export type * from "./local/types";
