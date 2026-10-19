import { StatusBar } from "expo-status-bar";
import { SafeAreaProvider } from "react-native-safe-area-context";

import { DocumentsScreen } from "./documents";

export function App() {
  return (
    <SafeAreaProvider>
      <DocumentsScreen />
      <StatusBar style="light" />
    </SafeAreaProvider>
  );
}
