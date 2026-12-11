import { QueryClientProvider } from "@tanstack/react-query";
import { StrictMode, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router";
import { App } from "./App";
import { setLanguage, shownLanguage } from "./i18n";
import { ChannelLogoUrl } from "./live/logoUrl";
import { OfflinePage } from "./offline/OfflinePage";
import { newQueryClient } from "./queries";
import { keepScreens } from "./screens";
import { HeaderActions } from "./shell/headerActions";
import { startGamepad } from "./shell/gamepad";
import { startTv } from "./shell/tv";
import "./styles.css";

// The browser's until someone signs in: their profile's then (App.tsx).
void setLanguage(shownLanguage(null, null));

// A TV's browser lays out for the sofa, and its remote's arrows move focus.
startTv();
// A game controller moves focus as a remote does, in any browser.
startGamepad();

/** Draws the client in `root`: under `basename`, with a host's own controls in its headers, keeping screens unless told not to. */
export function mount(
  root: HTMLElement,
  options: {
    basename?: string;
    headerActions?: ReactNode;
    keepScreens?: boolean;
    channelLogoUrl?: (id: string) => string | undefined;
  } = {},
) {
  const { basename, headerActions, keepScreens: keeping = true, channelLogoUrl } = options;
  const client = newQueryClient();
  // The last screens, kept for whoever saw them and shown again at once.
  if (keeping) keepScreens(client);
  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={client}>
        <BrowserRouter basename={basename}>
          <HeaderActions.Provider value={headerActions ?? null}>
            <ChannelLogoUrl.Provider value={channelLogoUrl ?? null}>
              <App />
            </ChannelLogoUrl.Provider>
          </HeaderActions.Provider>
        </BrowserRouter>
      </QueryClientProvider>
    </StrictMode>,
  );
}

/** Draws the app opened offline (offline/OfflinePage.tsx): its downloads alone, with no server to ask. */
export function mountOffline(root: HTMLElement) {
  createRoot(root).render(
    <StrictMode>
      <QueryClientProvider client={newQueryClient()}>
        <BrowserRouter>
          <OfflinePage />
        </BrowserRouter>
      </QueryClientProvider>
    </StrictMode>,
  );
}
