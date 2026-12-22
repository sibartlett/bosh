import type { components } from "../web/src/schema";
import { allMovieIds, demoUrl, movies, seesShow, showId, shows, showTitle, showYear, visibleMovies } from "./catalog";
import { day, hour, noItems, relativeTime, type DemoClock } from "./clock";
import { createDownloads } from "./downloads";
import films from "./media.json";
import { json } from "./respond";
import { showMetadata, titleMetadata, withinAge } from "./metadata";
import { liveLineup } from "./schedule";

type Schema = components["schemas"];
export const libraries = [movies, shows];
export const libraryList = { items: libraries };
export const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
export const serverName = "Bosh Demo";

export const ownerId = "demo-profile";
export const childId = "demo-jamie"; // Existing browser state is keyed by profile ID.
const accountId = "demo-account";
const guestId = "demo-guest";
const profilePictures = demoUrl("avatars/");

type AgeLimit = Schema["AgeLimit"];

const ratingSystems: Schema["RatingSystems"] = {
  items: [
    {
      country: "US",
      ratings: [
        { rating: "G", age: 0 },
        { rating: "PG", age: 8 },
        { rating: "PG-13", age: 13 },
        { rating: "R", age: 17 },
      ],
    },
  ],
};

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
type Chosen = {
  appearance?: Partial<Schema["AppearanceView"]>;
  autoplay?: boolean;
};

export function createHousehold(
  clock: DemoClock,
  chosen: (id: string) => Chosen,
  ages: { load: (id: string) => unknown; keep: (id: string, limit: AgeLimit | null) => boolean },
) {
  // Read each time, as another tab can have changed it; the one set here when it couldn't be kept.
  let setHere: { limit: AgeLimit | null } | undefined;
  const childLimit = () => {
    const kept = setHere ? setHere.limit : ages.load(childId);
    return kept !== undefined && validAge(kept, currentMonth()) ? kept : clock.birthday;
  };
  const ageOfProfile = (id: string, now = currentMonth()) => profileAge(id, childLimit(), now);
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
    household.map(({ id, name, picture }) => ({ id, name, picture: picture ?? null })),
    { owner: ownerId, riley: "demo-riley", child: childId },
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
      // Downloads show, with a sample of each profile's; the demo converts nothing, so none moves on.
      profile: { ...(householdProfile(id) ?? household[0]!), downloads: true },
      server: { owner: "Alex", country: "CA", home: true },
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
            made_by: "Alex",
            role: "member",
            state: "waiting",
            limits: {},
            limits_unreadable: false,
          },
        ] satisfies Schema["InvitationView"][];
      case "/api/v1/auth/invitations/demo-invitation":
        return { expires: timeFrom(2 * day), server: serverName } satisfies Schema["InvitationPreviewView"];
      case "/api/v1/labels":
        return noItems;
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
      const month = currentMonth();
      const age = ageOfProfile(found.id, month);
      if (current !== ownerId && ["limits", "sees", "sees/check"].includes(profilePath[2] ?? "")) return;
      switch (profilePath[2]) {
        case "libraries":
          return { ...libraryList, own_order: false } satisfies Schema["ProfileLibrariesView"];
        case "limits": {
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
              hidden: [],
              offline_days: null,
              libraries: null,
              live_groups: null,
              live_tv: { watch: ageAllowsLive(age), record: found.role === "owner" },
              show: "as_well",
              shown: [],
              streams: 3,
              subtitles: true,
              unrated: age === null,
              wanting: found.role === "owner",
            },
            month,
          } satisfies Schema["ProfileLimitsInfo"];
        }
        case "sees": {
          const works = visibleMovies(age).length + Number(seesShow(age));
          const lines =
            age === null
              ? []
              : [
                  { kind: "age", text: "Works rated for age " + age + " and under." },
                  { kind: "unrated", text: "Unrated works are hidden." },
                ];
          return {
            profile: found.id,
            name: found.name,
            works,
            of: movies.works + shows.works,
            lines,
          } satisfies Schema["Sees"];
        }
        case "sees/check": {
          const q = query.get("q")?.trim().toLowerCase();
          if (!q) return noItems;
          const titles = [
            ...films.filter(({ id }) => allMovieIds.includes(id)),
            { id: showId, title: showTitle, year: showYear },
          ];
          const items = titles
            .filter(({ title }) => title.toLowerCase().includes(q))
            .map(({ id, title, year }) => {
              const rating = (id === showId ? showMetadata : titleMetadata[id])?.contentRating;
              const sees = withinAge(rating, age);
              const reasons = sees
                ? []
                : [
                    {
                      against: true,
                      text: "Rated " + rating + ", above " + found.name + "’s age limit of " + age + ".",
                    },
                  ];
              return { id, title, year, sees, reasons } satisfies Schema["CheckedWork"];
            });
          return { items };
        }
        default:
          return found;
      }
    }
  }

  function changeAge(path: string, viewer: string, body: Record<string, unknown>): Response | undefined {
    if (path !== `/api/v1/profiles/${childId}/limits` || viewer !== ownerId) return;
    const before = householdRead(path, viewer, new URLSearchParams()) as Schema["ProfileLimitsInfo"];
    const age = body.age;
    if (!validAge(age, before.month))
      return json(
        {
          code: "invalid",
          message: "Choose a valid age limit.",
          details: { fields: { age: "Choose a valid age limit." } },
        },
        { status: 422 },
      );
    const original: Record<string, unknown> = { ...before.limits };
    if (
      Object.entries(body).some(
        ([key, value]) => key !== "age" && JSON.stringify(value) !== JSON.stringify(original[key]),
      )
    )
      return json({ code: "forbidden", message: "The demo supports changes to Maya’s age limit." }, { status: 403 });
    setHere = ages.keep(childId, age) ? undefined : { limit: age };
    return json(householdRead(path, viewer, new URLSearchParams()));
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

  return { householdProfile, signedIn, householdRead, changeProfile, anyProfile, downloads, ageOfProfile, changeAge };
}
