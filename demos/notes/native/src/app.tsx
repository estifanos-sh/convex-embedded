import { ConvexProvider } from "convex/react";
import { StatusBar } from "expo-status-bar";
import { SafeAreaProvider } from "react-native-safe-area-context";

import { QueryBoundary } from "./boundary";
import { client } from "./client";
import { DocumentsFailure, DocumentsScreen } from "./documents";

export function App() {
  return (
    <SafeAreaProvider>
      <ConvexProvider client={client}>
        <QueryBoundary
          fallback={(error, retry) => <DocumentsFailure error={error} onRetry={retry} />}
        >
          <DocumentsScreen />
        </QueryBoundary>
      </ConvexProvider>
      <StatusBar style="light" />
    </SafeAreaProvider>
  );
}
