import { ConvexQueryClient } from "@convex-dev/react-query";
import { QueryClient } from "@tanstack/react-query";
import { ConvexProvider, type ConvexReactClient } from "convex/react";
import { createElement } from "react";

import { ConvexEmbeddedClient } from "../../src/browser.ts";

// The embedded client is the client Convex's own React bindings take: the type checker holds
// `ConvexProvider` and TanStack Query's Convex adapter to that here, and nothing runs it.
declare const client: ConvexEmbeddedClient;
const provided: ConvexReactClient = client;
createElement(ConvexProvider, { client: provided });
new ConvexQueryClient(client).connect(new QueryClient());
