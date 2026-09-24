import { revisions } from "./embedded";

export const { create, get, list, restore, remove } = revisions("documents");
