declare module "react-native/Libraries/Blob/BlobManager" {
  /** React Native's registry of the Blobs its native blob module holds (`Libraries/Blob`). */
  const BlobManager: {
    createFromOptions(options: {
      blobId: string;
      offset: number;
      size: number;
      type: string;
      lastModified: number;
      /** The collector of a Blob over the same `blobId`, which the new Blob shares. */
      __collector?: object;
    }): Blob;
  };
  export default BlobManager;
}

declare module "react-native/Libraries/Blob/BlobRegistry" {
  /** How many Blobs `BlobManager` made over `id` that `close` has not released, else `false`. */
  export function has(id: string): number | boolean;
}

declare module "react-native/Libraries/Types/CodegenTypes" {
  /** The codegen's name for an object it passes through as it is. */
  export type UnsafeObject = object;
}
