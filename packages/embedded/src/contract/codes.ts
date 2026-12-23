import type { Stable } from "../../../../docs/spec/errors/codes.yaml";
/** {@link Stable} */
export const EMBEDDED_ERROR_CODES = {
  EMBEDDED_CLOSED: "method called after shutdown began",
  EMBEDDED_OFFLINE: "hosted-only work has no reachable deployment",
  EMBEDDED_DEPENDENCY_FAILED: "required insert, upload, or schedule producer cannot apply",
  EMBEDDED_PROTOCOL_MISMATCH: "client and deployment wire contracts differ",
  EMBEDDED_STORAGE: "local durable storage could not open or commit",
  EMBEDDED_COMMIT_INDETERMINATE: "local commit outcome requires reopening and mutation-id recovery",
  EMBEDDED_STORE_ENDED:
    "the local store instance ended after a durable sync failed, a store job panicked or the engine met corrupt bytes, and must reopen; a corrupt store reopens emptied, its unsent writes replayed",
  EMBEDDED_STORE_INCOMPATIBLE:
    "the local store's outbox of unsent writes cannot be read; it was preserved and opens only after a reset",
  EMBEDDED_RUNTIME: "the device-local runtime could not start, or has since failed",
  EMBEDDED_REPLICATION: "replication failed while the device-local runtime stayed usable",
  EMBEDDED_DESYNC: "the deployment's disclosed members cannot be resolved by this replica",
  EMBEDDED_UNSUPPORTED:
    "the device cannot honour this part of Convex's surface: a refused option, a browser without OPFS, or a replicated function reaching a table not replicated",
  EMBEDDED_UNHELD:
    "a field, row or file the device does not hold yet is named offline; it is read or written once it has arrived",
  EMBEDDED_INVALID_ARGUMENT: "a caller passed input the called API does not accept",
  EMBEDDED_INVARIANT: "an internal engine or binding assumption broke; this is a bug",
  EMBEDDED_DEFINITION: "a schema or function definition is invalid, or could not be bundled",
  EMBEDDED_REJECTED: "the application's own handler refused the write on the deployment",
  EMBEDDED_INADMISSIBLE: "the write crossed a bound, which its refusal names",
  EMBEDDED_REPLAY_RECLAIMED:
    "the deployment no longer holds the write's answer: this device was removed, or a copy of its store used its place; the write may have been applied",
  EMBEDDED_PEER_REFUSED:
    "a peer's link or a carried batch was refused, `data.reason` naming why; nothing was written",
  EMBEDDED_SEALED:
    "a sealed value did not open: `data.reason` is `forged` (it does not authenticate, or no admitted sender sealed it) or `shape` (its plaintext is not what its validator declares) or `unsuited` (it names a suite this version does not read); a write is refused with it, `unsuited`, writing nothing: one of a suite the deployment does not declare, and a device's seal or move to a keyring, or membership removal from an audience or beside a member account, that stopped at an entry of one",
  EMBEDDED_HOSTED_INDETERMINATE:
    "a hosted write returned no definitive result; the deployment may have committed it",
} satisfies Record<string, string>;
