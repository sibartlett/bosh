// What the limits editor's tests share: a server holding one profile's
// limits, its main profile's above them, the server's labels and two
// countries' ratings, answering as the real one does.
import type { Handler } from "../testing";
import { noLimits, type Limits } from "./data";

/** What a rating for `age` means, in the server's words. */
export const meaning = (age: number) => (age === 0 ? "Suitable for all" : `Suitable for ${age} and over`);

export const ratings = {
  items: [
    {
      country: "GB",
      ratings: [
        { rating: "U", age: 0, meaning: meaning(0) },
        { rating: "PG", age: 8, meaning: meaning(8) },
        { rating: "12A", age: 12, meaning: meaning(12) },
        { rating: "15", age: 15, meaning: meaning(15) },
        { rating: "18", age: 18, meaning: meaning(18) },
      ],
    },
    {
      country: "US",
      ratings: [
        { rating: "G", age: 0, meaning: meaning(0) },
        { rating: "PG", age: 10, meaning: meaning(10) },
        { rating: "PG-13", age: 13, meaning: meaning(13) },
        { rating: "R", age: 17, meaning: meaning(17) },
        { rating: "NC-17", age: 18, meaning: meaning(18) },
      ],
    },
  ],
};

/** A profile's limits on a server: what's set, and what was sent. */
export function limitsServer(
  profile: string,
  start: Partial<Limits> = {},
  options: {
    role?: string;
    month?: { year: number; month: number };
    within?: { profile: string; name: string; limits: Partial<Limits> };
    labels?: string[];
    /** The account's main profile's own limits. */
    main?: boolean;
    hasPin?: boolean;
    /** The account's devices a profile may be allowed to download to. */
    devices?: { id: string; name: string; kind: "browser" | "app"; seen: number }[];
    refuse?: (body: Limits) => { field: string; message: string } | null;
  } = {},
) {
  let limits: Limits = { ...noLimits(), ...start };
  const within = options.within
    ? { ...options.within, limits: { ...noLimits(), ...options.within.limits } }
    : undefined;
  const info = () => ({
    profile,
    role: options.role ?? "member",
    limits,
    month: options.month ?? { year: 2026, month: 11 },
    main: options.main ?? false,
    has_pin: options.hasPin ?? false,
    devices: options.devices ?? [],
    ...(within ? { within } : {}),
  });
  const routes: Record<string, Handler> = {
    [`GET /api/v1/profiles/${profile}/limits`]: () => ({ status: 200, body: info() }),
    [`PUT /api/v1/profiles/${profile}/limits`]: (body) => {
      const refused = options.refuse?.(body as Limits);
      if (refused)
        return {
          status: 422,
          body: {
            code: "invalid",
            message: "Check the limits.",
            details: { fields: { [refused.field]: refused.message } },
          },
        };
      limits = body as Limits;
      return { status: 200, body: info() };
    },
    [`GET /api/v1/profiles/${profile}/sees`]: () => ({
      status: 200,
      body: {
        profile,
        name: "Kids",
        works: limits.age ? 96 : 1570,
        of: 1570,
        lines: [
          {
            kind: "libraries",
            text: limits.libraries ? "Kids Movies only." : "Every library, and new ones as they're added.",
          },
          { kind: "age", text: limits.age ? "Works rated for age 9 and under (PG in the UK)." : "Every age rating." },
          ...(limits.hidden.length
            ? [{ kind: "hidden", text: `Never anything labeled ${limits.hidden.join(", ")}.` }]
            : []),
        ],
        ...(within
          ? { within: { name: within.name, lines: [{ kind: "age", text: "Works rated for age 12 and under." }] } }
          : {}),
      },
    }),
    [`GET /api/v1/profiles/${profile}/sees/check`]: (_, url) => ({
      status: 200,
      body: {
        items: url.searchParams.get("q")?.toLowerCase().startsWith("ten")
          ? [
              {
                id: "w1",
                title: "Tenet",
                year: 2020,
                sees: false,
                reasons: [
                  { against: false, text: "It's in Movies." },
                  { against: true, text: "It's rated 12A, for 12 and over, above Kids' 9." },
                ],
              },
            ]
          : [],
      },
    }),
    "GET /api/v1/labels": () => ({
      status: 200,
      body: { items: options.labels ?? ["Christmas", "Family Night", "Scary"] },
    }),
    "GET /api/v1/limits/ratings": () => ({ status: 200, body: ratings }),
  };
  return {
    routes,
    get limits() {
      return limits;
    },
  };
}
