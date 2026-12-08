import { createContext } from "react";

/** A host may supply a channel logo address in place of the server's. */
export const ChannelLogoUrl = createContext<((id: string) => string | undefined) | null>(null);
