// Signing out, from the user menu or Who's watching: this account's
// downloads leave the browser once it's done, what was played offline
// sent first (downloads/collector.ts), and what the browser kept for the
// account goes with them: the cache, the screens kept (screens.ts) and the
// look; then the sign-in page, or the provider that signed the browser in
// when the owner chose to sign out there too (its end-session address).
import { onlineManager, useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router";
import { api, call, type Me } from "../api";
import { leaveHere } from "../downloads/collector";
import { forgetScreens } from "../screens";
import { dropLook } from "../shell/look";
import { browser } from "../sso/data";
import { meQuery } from "./session";

export function useSignOut() {
  const client = useQueryClient();
  const navigate = useNavigate();
  return useMutation({
    mutationFn: async () => {
      // Out of reach, it fails before anything here is undone for it, such as this browser's notifications.
      if (!onlineManager.isOnline()) await call(api.GET("/api/v1/server"));
      const me = client.getQueryData<Me>(meQuery.queryKey);
      return leaveHere(me?.account.id, () => call(api.POST("/api/v1/auth/sign-out")));
    },
    onSuccess: (answer) => {
      client.clear();
      forgetScreens();
      dropLook();
      // When the browser was last used, as older versions kept it here: the server keeps it now.
      try {
        localStorage.removeItem("bosh.used");
      } catch {
        // Storage that can't be reached has nothing to clear.
      }
      const there = (answer as { sign_out_at?: string } | undefined)?.sign_out_at;
      if (there && /^https?:\/\//i.test(there)) browser.go(there);
      else void navigate("/sign-in", { replace: true });
    },
  });
}
