import { registerRootComponent } from "expo";
import * as React from "react";
import { Text, View } from "react-native";

import { run } from "./run";

/**
 * The memory diagnostics' app: the demo's native app with this entry instead of the demo's
 * (`node packages/embedded/bench/native/diagnose.ts`), which runs the bench's field and file
 * workloads once on launch.
 */
function Diagnostics() {
  const [state, setState] = React.useState("running");
  React.useEffect(() => {
    void run().then(() => setState("finished"));
  }, []);
  return (
    <View style={{ alignItems: "center", flex: 1, justifyContent: "center" }}>
      <Text>{`Convex Embedded memory diagnostics: ${state}`}</Text>
    </View>
  );
}

registerRootComponent(Diagnostics);
