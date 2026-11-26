// What Account's pages ask the server (specs/accounts.md), and the names
// they share: who's signed in decides which pages there are.
import type { Me } from "../api";
import { api, call } from "../api";
import { t } from "../i18n";
import type { components } from "../schema";

export type Profile = components["schemas"]["ProfileView"];
export type Account = components["schemas"]["AccountView"];
export type Session = components["schemas"]["SessionView"];
export type Pick = components["schemas"]["PickView"];
export type Role = components["schemas"]["RoleName"];
export type Subtitles = components["schemas"]["SubtitlesName"];

/** Account's areas: every profile has the first group (Quick Connect too); the account's main profile, both. */
export type AreaId = "profile" | "notifications" | "profiles" | "sign-in" | "sessions" | "apps" | "quick-connect" | "data";

export const groups: { id: "you" | "account"; areas: AreaId[] }[] = [
  { id: "you", areas: ["profile", "notifications", "quick-connect"] },
  { id: "account", areas: ["profiles", "sign-in", "sessions", "apps", "data"] },
];

/** The areas a later phase brings: their place is kept, with what comes. */
export const later = new Set<AreaId>(["notifications", "apps", "data"]);

/** Whether the area is there for who's signed in: a profile that isn't the main one has only its own. */
export function opens(me: Me, area: string | undefined): area is AreaId {
  const group = groups.find((g) => g.areas.includes(area as AreaId));
  if (!group) return false;
  return group.id === "you" || me.profile.main;
}

export function roleName(role: Role): string {
  return t(`common:roles.${role}`);
}

export const accountQuery = {
  queryKey: ["account"],
  queryFn: () => call(api.GET("/api/v1/account")),
};

export function profileQuery(id: string) {
  return {
    queryKey: ["profile", id],
    queryFn: () => call(api.GET("/api/v1/profiles/{id}", { params: { path: { id } } })),
  };
}

/** The account's profiles as any of them sees them ("Who's watching?"). */
export const picksQuery = {
  queryKey: ["account", "picks"],
  queryFn: () => call(api.GET("/api/v1/account/profiles")),
};

export const sessionsQuery = {
  queryKey: ["account", "sessions"],
  queryFn: () => call(api.GET("/api/v1/account/sessions")),
};

/** A browser as people name it ("Chrome on a Mac"), from what it says it is, and the icon for it. */
export function browserOf(agent: string): { name: string; icon: "computer" | "phone" | "tv" } {
  const a = agent.toLowerCase();
  const browser = /edg(a|ios)?\//.test(a)
    ? "edge"
    : a.includes("opr/") || a.includes("opios") || a.includes("opera")
      ? "opera"
      : a.includes("samsungbrowser")
        ? "samsung"
        : a.includes("firefox/") || a.includes("fxios")
          ? "firefox"
          : a.includes("chrome/") || a.includes("crios")
            ? "chrome"
            : a.includes("safari/")
              ? "safari"
              : null;
  const tv = /smart-?tv|tizen|web0s|webos|hbbtv|appletv|crkey|bravia|android tv/.test(a);
  const system = tv
    ? "tv"
    : a.includes("iphone")
      ? "iphone"
      : a.includes("ipad")
        ? "ipad"
        : a.includes("android")
          ? "android"
          : a.includes("windows")
            ? "windows"
            : /\bcros\b/.test(a)
              ? "chromeos"
              : a.includes("mac os") || a.includes("macintosh")
                ? "mac"
                : a.includes("linux")
                  ? "linux"
                  : null;
  const icon = tv ? "tv" : system === "iphone" || (system === "android" && a.includes("mobile")) ? "phone" : "computer";
  if (!browser) return { name: system ? t("account:sessions.aBrowserOn", { system: t(`account:sessions.systems.${system}`) }) : t("account:sessions.aBrowser"), icon };
  const named = t(`account:sessions.browsers.${browser}`);
  if (!system) return { name: named, icon };
  return { name: t("account:sessions.on", { browser: named, system: t(`account:sessions.systems.${system}`) }), icon };
}
