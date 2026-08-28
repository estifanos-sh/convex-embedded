export type TextSplice = {
  delete: number;
  index: number;
  insert: string;
};

/**
 * What `documents:read` returns for one open document. `body` is absent by design: it is an
 * `e.loro()` structural field reachable only through `documents:body` / `documents:bodyApply`.
 */
export type DocumentSnapshot = {
  id: string;
  title: string;
};

/** Local durability of the collaborative title, kept distinct from deployment replication. */
export type DocumentSaveState = "dirty" | "error" | "saved" | "saving";
