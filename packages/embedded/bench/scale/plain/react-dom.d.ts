// The one `react-dom` entry the plain page uses; this package installs no `@types/react-dom`.
declare module "react-dom/client" {
  import type { ReactNode } from "react";
  export function createRoot(container: Element): { render(children: ReactNode): void };
}
