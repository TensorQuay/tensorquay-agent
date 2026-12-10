import { useState, type ReactNode } from "react";

import { SplitContext, type SplitMode } from "../files/split-context";

/**
 * The Files panel's split, for tests that render the Screen panel by itself: docked, with the panel's own steps
 * (Expand to the split, the full width and back, Close to the panel), as FilesPanel provides them (WEB-U-565).
 */
export function SplitHarness({ children }: { children: ReactNode }) {
  const [mode, setMode] = useState<SplitMode>("panel");
  return (
    <SplitContext.Provider
      value={{
        docks: true,
        mode,
        expand: () => setMode("split"),
        toggleFull: () => setMode((now) => (now === "full" ? "split" : "full")),
        close: () => setMode("panel"),
      }}
    >
      {children}
    </SplitContext.Provider>
  );
}
