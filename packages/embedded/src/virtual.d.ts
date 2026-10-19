declare module "virtual:convex-embedded" {
  export const modules: Record<string, () => Promise<Record<string, unknown>>>;
  /** The device pack, base64: the application's functions as the QuickJS bytecode the core runs. */
  export const pack: string;
  export const localModules: Record<string, () => Promise<unknown>>;
  export const embeddedManifest: import("./bundler").EmbeddedFunctionManifest;
  export const embeddedSchema: import("./bundler").EmbeddedGeneratedSchema;
}

declare module "virtual:convex-embedded/identity" {
  export const embeddedIdentity: {
    moduleGraphHash: string;
    schemaHash: string;
  };
  export const embeddedShell: string | null;
}
