declare module "expo" {
  export function requireOptionalNativeModule<T>(name: string): T | null;
}

declare module "react-native/Libraries/Blob/BlobManager" {
  /** React Native's registry of the Blobs its native blob module holds (`Libraries/Blob`). */
  const BlobManager: {
    createFromOptions(options: {
      blobId: string;
      offset: number;
      size: number;
      type: string;
      lastModified: number;
    }): Blob;
  };
  export default BlobManager;
}
