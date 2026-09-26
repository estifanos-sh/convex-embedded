const STORAGE_ID_KEY = "convex-embedded.storageId";
const STORAGE_ID_PATTERN = /^[0-9a-zA-Z_.-]+$/;
const DEFAULT_STORAGE_ID = "origin";

export function browserStoragePath(storageId: string): string {
  return `convex-embedded-${storageId}.db`;
}

export function browserStorageId(): string {
  const storage = localStorageLike();
  const stored = readStorageId(storage);
  if (stored) return stored;

  writeStorageId(storage, DEFAULT_STORAGE_ID);
  return DEFAULT_STORAGE_ID;
}

function readStorageId(storage: StorageLike | undefined): string | undefined {
  try {
    const value = storage?.getItem(STORAGE_ID_KEY);
    return value && STORAGE_ID_PATTERN.test(value) ? value : undefined;
  } catch {
    return undefined;
  }
}

function writeStorageId(storage: StorageLike | undefined, value: string): void {
  try {
    storage?.setItem(STORAGE_ID_KEY, value);
  } catch {}
}

declare const localStorage: StorageLike | undefined;

function localStorageLike(): StorageLike | undefined {
  return typeof localStorage === "undefined" ? undefined : localStorage;
}

interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}
