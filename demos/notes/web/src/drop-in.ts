import { ConvexQueryClient } from "@convex-dev/react-query";
import { QueryClient } from "@tanstack/react-query";
import { ConvexProvider, type ConvexReactClient } from "convex/react";
import { createElement } from "react";

import { client } from "./lib/client";

// The embedded client is the client Convex's own React bindings take: the type checker holds
// `ConvexProvider` and TanStack Query's Convex adapter to that here, and nothing imports it.
const provided: ConvexReactClient = client;
createElement(ConvexProvider, { client: provided });
const convexQueryClient = new ConvexQueryClient(client);
convexQueryClient.connect(new QueryClient());
