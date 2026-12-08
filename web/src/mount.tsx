import { QueryClientProvider } from "@tanstack/react-query";
import { StrictMode, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";
import { App } from "./App";
import { usesServerTransport } from "./api";
import { setLanguage } from "./i18n";
import { newQueryClient } from "./queries";
import { keepScreens } from "./screens";
import { HeaderActions } from "./shell/headerActions";
import { startGamepad } from "./shell/gamepad";
import { startTv } from "./shell/tv";
import "./styles.css";

// English until someone signs in: their profile's then (App.tsx).
void setLanguage("en");

// A TV's browser lays out for the sofa, and its remote's arrows move focus.
startTv();
// A game controller moves focus as a remote does, in any browser.
startGamepad();

export function mount(root: HTMLElement, basename?: string, headerActions?: ReactNode) {
  const client = newQueryClient();
  // The last screens, kept for whoever saw them and shown again at once.
  if (usesServerTransport()) keepScreens(client);
  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={client}>
        <BrowserRouter basename={basename}>
          <HeaderActions.Provider value={headerActions ?? null}>
            <App />
          </HeaderActions.Provider>
        </BrowserRouter>
      </QueryClientProvider>
    </StrictMode>,
  );
}
