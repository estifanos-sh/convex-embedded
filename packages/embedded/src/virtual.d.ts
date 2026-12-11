declare module "virtual:convex-embedded" {
  // docs/spec/runtime/entries.yaml, Registry
  export const pack: {
    root: string;
    files: Record<string, { size: number; url?: string }>;
    key?: string;
  };
  export const localModules: Record<string, () => Promise<unknown>>;
  export const embeddedSchema: import("./bundler").EmbeddedGeneratedSchema;
}

declare module "virtual:convex-embedded/identity" {
  export const embeddedIdentity: {
    moduleGraphHash: string;
    schemaHash: string;
  };
  export const embeddedFunctions: import("./bundler").EmbeddedFunctionManifest;
  export const embeddedShell: string | null;
}
