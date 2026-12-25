import { foundBy } from "../web/src/caseless";
import type { components } from "../web/src/schema";
import { showIds } from "./series";
import { allMovieIds, demoUrl, movies, reasonHidden, shows } from "./catalog";
import { day, hour, noItems, relativeTime, type DemoClock } from "./clock";
import { createDownloads } from "./downloads";
import { invalid, json } from "./respond";
import { cleanLabels, orderedLibraries, type LibraryState, type Limits } from "./library";
import { ratingSystems, titleMetadata, withinAge } from "./metadata";
import { liveLineup } from "./schedule";
import type { State } from "./state";

type Schema = components["schemas"];
export const libraries = [movies, shows];
export const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
export const serverName = "Bosh Demo";

export const ownerId = "demo-profile";
export const childId = "demo-jamie"; // Existing browser state is keyed by profile ID.
const accountId = "demo-account";
const guestId = "demo-guest";
const profilePictures = demoUrl("avatars/");

type AgeLimit = Schema["AgeLimit"];

/** The sample server's country, which a rating without one is for. */
export const SERVER_COUNTRY = "CA";

const ratingAge = (country: string, rating: string) =>
  ratingSystems.items.find((system) => system.country === country)?.ratings.find((item) => item.rating === rating)?.age;

function validAge(value: unknown, now: Schema["Month"]): value is AgeLimit | null {
  if (value === null) return true;
  if (typeof value !== "object") return false;
  const limit = value as AgeLimit;
  switch (limit.how) {
    case "age":
      return Number.isInteger(limit.age) && limit.age >= 0 && limit.age <= 21;
    case "rating":
      return ratingAge(limit.country, limit.rating) !== undefined;
    case "birthday":
      return (
        Number.isInteger(limit.year) &&
        limit.year > 0 &&
        Number.isInteger(limit.month) &&
        limit.month >= 1 &&
        limit.month <= 12 &&
        (limit.year < now.year || (limit.year === now.year && limit.month <= now.month))
      );
    default:
      return false;
  }
}

function currentMonth(): Schema["Month"] {
  const now = new Date();
  return { year: now.getFullYear(), month: now.getMonth() + 1 };
}

export function profileAge(id: string, limit: AgeLimit | null, now = currentMonth()) {
  // As the client's birthdayAge (web/src/limits/data.ts), which can't be imported without its i18n.
  if (id !== childId || !limit) return null;
  if (limit.how === "age") return limit.age;
  if (limit.how === "rating") return ratingAge(limit.country, limit.rating) ?? 0;
  const age = Math.max(0, now.year - limit.year - Number(now.month < limit.month));
  return age < 21 ? age : null;
}

export function ageAllowsLive(age: number | null) {
  return liveLineup.every((id) => withinAge(titleMetadata[id]?.contentRating, age));
}

/** What a profile chose for itself: its look, and whether it plays on. */
type Chosen = Pick<State, "appearance" | "autoplay" | "details">;

export function createHousehold(
  clock: DemoClock,
  lib: LibraryState,
  chosen: (id: string) => Chosen,
  ages: { load: (id: string) => unknown; keep: (id: string, limit: AgeLimit | null) => boolean },
  titles: () => Schema["WorkInfo"][],
) {
  // Read each time, as another tab can have changed it; the one set here when it couldn't be kept.
  let setHere: { limit: AgeLimit | null } | undefined;
  const childLimit = () => {
    const kept = setHere ? setHere.limit : ages.load(childId);
    return kept !== undefined && validAge(kept, currentMonth()) ? kept : clock.birthday;
  };
  const ageOfProfile = (id: string, now = currentMonth()) => profileAge(id, childLimit(), now);
  // Only Maya's viewing is limited.
  const limitsOf = (id: string, now = currentMonth()): Limits | null =>
    id === childId ? { ...lib.child, age: ageOfProfile(id, now), name: householdProfile(id)!.name } : null;
  const timeFrom = relativeTime(clock.startedAt);
  const created = timeFrom(-48 * day);

  const profile = (
    id: string,
    name: string,
    account: string,
    main: boolean,
    role: Schema["RoleName"],
  ): Schema["ProfileView"] => ({
    id,
    name,
    account,
    main,
    role,
    created,
    has_pin: false,
    subtitles: "off",
    picture: `${profilePictures}${name.toLowerCase()}.webp`,
    appearance: { theme: "bosh", fonts: "bosh", size: "standard" },
    playing: { autoplay: true },
  });
  const household = [
    profile(ownerId, "Alex", accountId, true, "owner"),
    profile("demo-riley", "Riley", accountId, false, "member"),
    profile(childId, "Maya", accountId, false, "member"),
  ];
  const guest = profile("demo-sam", "Sam", guestId, true, "member");
  // Each view is shared by every answer that holds it, so a change shows everywhere at once.
  const choose = (view: Schema["ProfileView"], change: Chosen) => {
    Object.assign(view, change.details);
    view.appearance = { ...view.appearance, ...change.appearance };
    if (change.autoplay !== undefined) view.playing = { autoplay: change.autoplay };
  };
  for (const view of [...household, guest]) choose(view, chosen(view.id));
  const account = (
    id: string,
    name: string,
    profiles: Schema["ProfileView"][],
    home: boolean,
  ): Schema["AccountView"] => ({
    id,
    name,
    profiles,
    home,
    created,
    last_seen: timeFrom(-hour),
    profiles_at_most: 5,
    password: true,
    password_change_needed: false,
    two_step: false,
    two_step_app: false,
    passkeys: 0,
    has_second_step: false,
    two_step_required: false,
  });
  const accounts = [account(accountId, "alex", household, true), account(guestId, "sam", [guest], false)];
  const householdProfile = (id: string) => household.find((profile) => profile.id === id);
  const downloads = createDownloads(
    clock.startedAt,
    household,
    { owner: ownerId, riley: "demo-riley", child: childId },
    (id, work) => !reasonHidden(lib, limitsOf(id), work),
  );

  function signedIn(id: string): Schema["MeInfo"] {
    return {
      account: {
        id: accountId,
        name: "alex",
        password_change_needed: false,
        two_step_setup_needed: false,
        second_step: false,
        two_step: false,
        passkeys: false,
        recovery_codes_due: false,
        two_step_offer: false,
      },
      // Each profile starts with sample downloads.
      profile: { ...(householdProfile(id) ?? household[0]!), downloads: true },
      server: { owner: household[0]!.name, country: SERVER_COUNTRY, home: true },
    };
  }

  const browserSession = (id: string): Schema["SessionView"] => ({
    id: "demo-browser-session",
    current: true,
    profile: signedIn(id).profile,
    home_network: true,
    address: "192.0.2.10",
    user_agent: navigator.userAgent,
    created: timeFrom(-hour),
    last_used: new Date().toISOString(),
  });

  function limitsInfo(found: Schema["ProfileView"]): Schema["ProfileLimitsInfo"] {
    const month = currentMonth();
    return {
      profile: found.id,
      role: found.role,
      main: found.main,
      has_pin: found.has_pin,
      devices: downloads.limitsDevices(),
      rating_unknown: false,
      limits: {
        age: found.id === childId ? childLimit() : null,
        away: true,
        away_quality: "original",
        conversion: true,
        ...downloads.limitsOf(found.id),
        offline_days: null,
        live_groups: null,
        live_tv: { watch: ageAllowsLive(ageOfProfile(found.id, month)), record: found.role === "owner" },
        streams: 3,
        subtitles: true,
        ...(found.id === childId
          ? lib.child
          : { wanting: true, libraries: null, hidden: [], shown: [], show: "as_well", unrated: true }),
      },
      month,
    };
  }

  /** Maya's age limit in a line, as the server words it, without its own country's rating for that age or the next birthday. */
  function ageWords(age: number) {
    const limit = childLimit();
    if (limit?.how !== "rating")
      return age ? `Works rated for age ${age} and under.` : "Works rated for all ages only.";
    const line = `Works rated up to ${limit.rating} in the US`;
    if (!age) return `${line}, for all ages.`;
    return limit.rating.includes(String(age)) ? `${line}.` : `${line}, about age ${age}.`;
  }

  /** The limits in the server's words (crates/i18n/locales/en.json, `limits.sees`), for what a profile sees. */
  function limitLines(limits: Limits | null) {
    const lines: Schema["Sees"]["lines"] = [];
    const { age = null, unrated, hidden, shown, show } = limits ?? {};
    const add = (kind: string, text: string) => lines.push({ kind, text });
    const shared = orderedLibraries(lib, limits, libraries).map(({ name }) => name);
    if (!limits?.libraries) add("libraries", "Every library, and new ones as they're added.");
    else add("libraries", shared.length ? `Only ${shared.join(", ")}.` : "No library.");
    const labelled = shown?.length ? shown.join(", ") : null;
    if (age === null) add("age", "Every age rating.");
    else {
      add("age", ageWords(age));
      if (unrated) add("unrated", "Unrated works too.");
      else if (labelled && show === "as_well") add("unrated", "No unrated works, unless a label shows them.");
      else add("unrated", "No unrated works.");
    }
    if (hidden?.length) add("hidden", `Never anything labeled ${hidden.join(", ")}.`);
    if (labelled && show === "instead") add("shown", `Only works labeled ${labelled}.`);
    else if (labelled && age !== null) add("shown", `Also works labeled ${labelled}, whatever their rating.`);
    else if (labelled) add("shown", "Labels set to show works past an age limit change nothing until one is set.");
    add("playing", "3 streams at once.");
    return lines;
  }

  function householdRead(path: string, current: string, query: URLSearchParams): unknown {
    switch (path) {
      case "/api/v1/account":
        return accounts[0];
      case "/api/v1/account/profiles":
        return household.map(
          ({ id, main, name, role, picture }) =>
            ({
              id,
              main,
              name,
              role,
              picture,
              current: id === current,
              pin_needed: false,
            }) satisfies Schema["PickView"],
        );
      case "/api/v1/account/sessions":
        return [browserSession(current)];
      case "/api/v1/account/apps":
        return {
          app_passwords: [
            {
              id: "demo-app-password",
              name: "Living Room TV",
              profile: household[0]!,
              created,
              last_used: timeFrom(-day),
              apps: 1,
            },
          ],
          jellyfin: [
            {
              id: "demo-jellyfin",
              app: "Swiftfin",
              device: "Kitchen iPad",
              version: "1.0",
              profile: household[0]!,
              signed_in_by: { by: "quick_connect", approved_by: household[0]! },
              address: "192.0.2.22",
              home_network: true,
              created,
              last_used: timeFrom(-2 * hour),
            },
          ],
        } satisfies Schema["AppsView"];
      case "/api/v1/accounts":
        return accounts;
      // Both accounts sign in with a password, and neither has two-step sign-in on. Named by their main profiles.
      case "/api/v1/sign-in/settings":
        return {
          two_step_required: false,
          password_sign_in: true,
          provider_on: false,
          with_password: accounts.length,
          with_second_step: 0,
          without_second_step: accounts.map(({ id, name, profiles }) => ({
            id,
            name: profiles.find((profile) => profile.main)?.name ?? name,
          })),
          password_only: [],
          passkeys_made_at: [],
        } satisfies Schema["SignInSettingsView"];
      case "/api/v1/invitations":
        return [
          {
            id: "demo-invitation",
            number: 1,
            created,
            expires: timeFrom(2 * day),
            home: false,
            note: "Movie night",
            made_by: household[0]!.name,
            role: "member",
            state: "waiting",
            limits: {},
            limits_unreadable: false,
          },
        ] satisfies Schema["InvitationView"][];
      case "/api/v1/auth/invitations/demo-invitation":
        return { expires: timeFrom(2 * day), server: serverName } satisfies Schema["InvitationPreviewView"];
      case "/api/v1/limits/ratings":
        return ratingSystems;
    }
    const accountPath = /^\/api\/v1\/accounts\/([^/]+)(\/sessions)?$/.exec(path);
    if (accountPath) {
      const found = accounts.find(({ id }) => id === accountPath[1]);
      if (found) return accountPath[2] ? (found.home ? [browserSession(current)] : []) : found;
    }
    const profilePath = /^\/api\/v1\/profiles\/([^/]+)(?:\/(libraries|limits|sees|sees\/check))?$/.exec(path);
    if (profilePath) {
      const found = [...household, guest].find(({ id }) => id === profilePath[1]);
      if (!found) return;
      const limits = limitsOf(found.id);
      if (current !== ownerId && ["limits", "sees", "sees/check"].includes(profilePath[2] ?? "")) return;
      switch (profilePath[2]) {
        case "libraries":
          return {
            items: orderedLibraries(lib, limitsOf(found.id), libraries),
            own_order: false,
          } satisfies Schema["ProfileLibrariesView"];
        case "limits":
          return limitsInfo(found);
        case "sees":
          return {
            profile: found.id,
            name: found.name,
            works: [...allMovieIds, ...showIds].filter((id) => !reasonHidden(lib, limits, id)).length,
            of: movies.works + shows.works,
            lines: limitLines(limits),
          } satisfies Schema["Sees"];
        case "sees/check": {
          const q = query.get("q")?.trim();
          if (!q) return noItems;
          const items = titles()
            .filter(({ title }) => foundBy(title, q))
            .map(({ id, title, year }) => {
              const reason = reasonHidden(lib, limits, id);
              const sees = !reason;
              const reasons = reason ? [{ against: true, text: reason }] : [];
              return { id, title, year, sees, reasons } satisfies Schema["CheckedWork"];
            });
          return { items };
        }
        default:
          return found;
      }
    }
  }

  function changeLimits(path: string, viewer: string, body: Record<string, unknown>): Response | undefined {
    if (path !== `/api/v1/profiles/${childId}/limits` || viewer !== ownerId) return;
    const maya = householdProfile(childId)!;
    const before = limitsInfo(maya);
    const age = body.age;
    if (!validAge(age, before.month)) return invalid("age", "Choose a valid age limit.");
    const original: Record<string, unknown> = { ...before.limits };
    if (
      Object.entries(body).some(
        ([key, value]) =>
          !["age", "hidden", "shown", "show", "libraries", "unrated", "wanting"].includes(key) &&
          JSON.stringify(value) !== JSON.stringify(original[key]),
      )
    )
      return json(
        { code: "forbidden", message: `The demo supports changes to ${maya.name}’s viewing and request limits.` },
        { status: 403 },
      );
    const { libraries: allowed, show, unrated, wanting, ...next } = { ...before.limits, ...body } as Schema["Limits"];
    if (allowed !== null && (!Array.isArray(allowed) || !allowed.every((id) => lib.order.includes(id))))
      return invalid("libraries", "Choose sample libraries.");
    const hidden = cleanLabels(next.hidden, "hidden");
    if (hidden instanceof Response) return hidden;
    const shown = cleanLabels(next.shown, "shown");
    if (shown instanceof Response) return shown;
    if (show !== "instead" && show !== "as_well") return invalid("show", "Choose how the labels apply.");
    if (typeof unrated !== "boolean") return invalid("unrated", "Choose whether unrated works show.");
    if (typeof wanting !== "boolean") return invalid("wanting", "Choose whether it can request titles.");
    lib.child = { libraries: allowed, hidden, shown, show, unrated, wanting };
    setHere = ages.keep(childId, age) ? undefined : { limit: age };
    return json(limitsInfo(maya));
  }

  /** A change of the profile's own look or autoplay: its view, changed. */
  function changeProfile(id: string, change: Chosen) {
    const view = householdProfile(id);
    if (view) choose(view, change);
    return view;
  }

  /** Any profile the demo has, the guest's included, with whether it's of the household. */
  function anyProfile(id: string) {
    const view = [...household, guest].find((each) => each.id === id);
    return view && { view, household: view.account === accountId };
  }

  return {
    householdProfile,
    signedIn,
    householdRead,
    changeProfile,
    anyProfile,
    downloads,
    ageOfProfile,
    limitsOf,
    changeLimits,
  };
}
