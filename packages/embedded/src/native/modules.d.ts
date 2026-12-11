// docs/spec/runtime/hermes.yaml, Untyped
declare module "react-native/Libraries/Blob/BlobManager" {
  const BlobManager: {
    createFromOptions(options: {
      blobId: string;
      offset: number;
      size: number;
      type: string;
      lastModified: number;
      __collector?: object;
    }): Blob;
  };
  export default BlobManager;
}

declare module "react-native/Libraries/Blob/BlobRegistry" {
  export function has(id: string): number | boolean;
}

declare module "react-native/Libraries/Types/CodegenTypes" {
  export type UnsafeObject = object;
}
