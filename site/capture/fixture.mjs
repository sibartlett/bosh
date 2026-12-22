export const artworkFiles = {
  lowWaterLogo: "./artwork/low-water-logo.svg",
  lowWater: "./artwork/low-water-dusk.webp",
  lastTrain: "./artwork/last-train.webp",
  lastTrainPoster: "./artwork/last-train-poster.webp",
  signalDrift: "./artwork/signal-drift.webp",
  wildCountry: "./artwork/wild-country.webp",
};

export const trainEpisodes = [
  { work: "llama-drama", title: "Night Service" },
  { work: "gran-dillama", title: "The Empty Platform" },
  { work: "llamigos", title: "End of the Line" },
].map(({ work, title }, index) => ({
  work,
  title,
  id: `sample-download-${index + 1}`,
  copy: `${work}-copy`,
  size: "720p",
  show: { id: "caminandes", title: "The Last Train", season: 1, number: index + 1 },
}));

// Fictional station marks drawn for the guide captures.
const stationMarks = [
  ["N6", "#993d30", "#fff0df", "M3 25h58", 23],
  ["CITY", "#285594", "#f1f5ff", "M4 28h56", 18],
  ["P1", "#ebd7a2", "#293540", "M51 5v24", 23],
  ["FS", "#2c694b", "#f3ffea", "M6 29 19 5", 23],
  ["S/S", "#493c70", "#f8e8ff", "M8 5h48", 20],
  ["WILD", "#467386", "#f3f7ff", "M5 28l8-8 6 6 6-10 7 12", 15],
  ["T&S", "#e0ad68", "#302315", "M6 7h52", 19],
  ["KITE", "#953e73", "#ffedf7", "M51 12l5 5-5 5-5-5z", 15],
];

export function channelLogo(index) {
  const mark = stationMarks[index - 1];
  if (!mark) return undefined;
  const [name, background, ink, rule, size] = mark;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 34"><rect width="64" height="34" rx="3" fill="${background}"/><path d="${rule}" stroke="${ink}" stroke-width="1.4" fill="none" opacity=".5"/><text x="30" y="23" fill="${ink}" font-family="Arial,sans-serif" font-size="${size}" font-weight="bold" text-anchor="middle">${name.replace("&", "&amp;")}</text></svg>`;
}

// Installed before the demo starts, in the capture browser only. The web client
// renders these responses through the same components it uses on a real server.
export function installCaptureFixture({ artwork, episodes, downloadSizes }) {
  const picture = (key, width = 1280, height = 720) => ({
    address: artwork[key],
    hash: key,
    width,
    height,
  });
  const trainPoster = picture("lastTrainPoster", 800, 1200);
  const train = {
    logo: null,
    title: "The Last Train",
    year: 2024,
    summary:
      "On the last overnight service out of the city, a conductor finds a passenger’s ticket dated for the following year.",
    genres: ["Drama", "Mystery"],
    credits: [],
    poster: trainPoster,
    backdrop: picture("lastTrain"),
  };

  const sampleTitles = {
    "coffee-run": {
      title: "Low Water",
      year: 2025,
      summary:
        "When a radio call cuts through the fog, a ferry operator sets out from a quiet island harbour to find who sent it.",
      backdrop: picture("lowWater"),
      logo: picture("lowWaterLogo", 1440, 400),
      logo_tone: "light",
    },
    charge: { title: "Signal Drift", year: 2024, backdrop: picture("signalDrift") },
    spring: { title: "Wild Country", year: 2023, backdrop: picture("wildCountry") },
    "llama-drama": { title: "Night Service", year: 2024, backdrop: picture("lastTrain") },
  };
  const showId = "caminandes";

  if (downloadSizes && navigator.serviceWorker) {
    // The demo's worker is scoped to /demo/. Use it to show both Downloads tabs.
    const worker = navigator.serviceWorker;
    const getRegistration = worker.getRegistration.bind(worker);
    worker.getRegistration = (url) => getRegistration(url === "/" ? location.href : url);
  }

  function home(data) {
    // These cards stand in for fictional titles. Keep the real films’ logos off them.
    const cards = new Map(
      data.rows
        .filter(({ kind }) => kind === "recently_added")
        .flatMap(({ items }) => items.map((work) => [work.id, { ...work, logo: null }])),
    );
    const seed = data.rows.find(({ kind }) => kind === "continue_watching");
    const continuing = [
      {
        ...cards.get("charge"),
        ...sampleTitles.charge,
        resume: { position_ms: 2_280_000, duration_ms: 5_760_000 },
      },
      {
        ...cards.get(showId),
        ...train,
        id: "llama-drama",
        kind: "episode",
        title: "Night Service",
        episode: {
          show: showId,
          show_title: train.title,
          season: 1,
          number: 1,
          next: false,
          still: train.backdrop,
          duration_ms: 2_640_000,
        },
        resume: { position_ms: 1_280_000, duration_ms: 2_640_000 },
      },
      {
        ...cards.get("spring"),
        ...sampleTitles.spring,
        resume: { position_ms: 720_000, duration_ms: 3_120_000 },
      },
    ];
    const playing = new Set([...continuing.map(({ id }) => id), showId]);
    const lead = cards.get("coffee-run");
    return {
      ...data,
      featured: [lead, ...Array.from(cards.values()).filter(({ id }) => id !== lead.id && !playing.has(id))]
        .slice(0, 6)
        .map((work) => ({
          library: "movies",
          work: { ...work, ...sampleTitles[work.id], resume: null },
        })),
      rows: [
        { ...seed, kind: "continue_watching", title: "Continue Watching", items: continuing },
        ...data.rows
          .filter(({ kind }) => kind !== "continue_watching")
          .map((row) => ({
            ...row,
            items: row.items.filter(({ id }) => id !== "coffee-run" && !playing.has(id)),
          }))
          // Five posters fill the desktop capture, the only one that shows this row. This also drops Coming soon,
          // whose real show is in `episodes`.
          .filter(({ items }) => items.length >= 5),
      ],
    };
  }

  const group = "screenshot-lineup";
  const scheduleOffsets = [0, 10, -15, -20, -5, 5, -10, 15];
  const lineup = [
    [
      "6.1",
      "Northline 6",
      "News",
      [
        [30, "Northline News at Seven"],
        [30, "Inside the Region"],
        [60, "The Evening Desk"],
        [30, "Crossing the Border"],
        [30, "Northline News at Ten"],
        [45, "Tomorrow’s Weather"],
      ],
    ],
    [
      "8.1",
      "CityView",
      "Drama",
      [
        [25, "Market Street"],
        [30, "The Flat Upstairs"],
        [60, "Harbour Patrol"],
        [60, "Cold Case County"],
        [45, "Under the Bridge"],
      ],
    ],
    [
      "11.1",
      "Public One",
      "Documentary",
      [
        [60, "The Great Lakes"],
        [60, "An Atlas of Rivers"],
        [60, "Open Archive"],
        [45, "After the Last Ferry"],
      ],
    ],
    [
      "20",
      "Field Sports",
      "Sports",
      [
        [90, "Riverside FC vs. Eastport"],
        [30, "Match Review"],
        [30, "Around the League"],
        [60, "Courtside Replay"],
      ],
    ],
    [
      "32",
      "Silver Screen",
      "Movie",
      [
        [120, "The Far Shore"],
        [90, "A Window at Noon"],
      ],
    ],
    [
      "41",
      "Wildline",
      "Nature",
      [
        [30, "Into the Boreal"],
        [30, "Night on the Coast"],
        [30, "Quiet Waters"],
        [60, "Mountain Seasons"],
        [45, "A World Below"],
      ],
    ],
    [
      "56",
      "Table & Stove",
      "Lifestyle",
      [
        [30, "The Weeknight Kitchen"],
        [25, "Market Day"],
        [60, "A Seat at the Table"],
      ],
    ],
    [
      "62",
      "Kite Kids",
      "Children",
      [
        [15, "Pip & Patch"],
        [30, "Maple Street Makers"],
        [30, "Little Planet"],
      ],
    ],
  ].map(([number, name, category, blocks], index) => ({
    channel: {
      id: `screenshot-channel-${index + 1}`,
      number,
      name,
      group,
      favorite: false,
      logo: true,
      logo_plate: "dark",
      twin: false,
      offline: false,
      quality: "hd",
    },
    category,
    startsAtMinute: scheduleOffsets[index],
    blocks,
  }));

  function guide(query) {
    const minute = 60_000;
    const from = Number(query.get("from"));
    const to = Number(query.get("to"));

    const offset = Number(query.get("cursor") ?? 0);
    const limit = Number(query.get("limit") ?? lineup.length);
    const rows = lineup.slice(offset, offset + limit).map(({ channel, category, startsAtMinute, blocks }) => {
      const anchor = Date.UTC(2026, 11, 7, 19) + startsAtMinute * minute;
      const cycle = blocks.reduce((sum, [duration]) => sum + duration * minute, 0);
      let start = anchor + Math.floor((from - anchor) / cycle) * cycle;
      const programs = [];
      while (start < to) {
        for (const [duration, title] of blocks) {
          const stop = start + duration * minute;
          if (stop > from && start < to)
            programs.push({
              start,
              stop,
              title,
              categories: [category],
              live: category === "Sports" || category === "News",
              movie: category === "Movie",
              new: category === "Drama",
            });
          start = stop;
        }
      }
      return { channel, programs };
    });
    return {
      rows,
      total: lineup.length,
      next: offset + rows.length < lineup.length ? String(offset + rows.length) : null,
    };
  }

  globalThis.boshCaptureTransport = (transport) => async (input, init) => {
    const request = new Request(input, init);
    const url = new URL(request.url);
    if (request.method !== "GET") return transport(request);
    const path = url.pathname;
    if (path === "/api/v1/live/groups") {
      return Response.json({
        favorites: 0,
        recent: 0,
        items: [{ id: group, name: "TV lineup", channels: lineup.length, pinned: false, start_here: true }],
      });
    }
    if (path === "/api/v1/live/start") {
      return Response.json({ favorites: false, recent: false, groups: [group], pinned: false });
    }
    if (path === "/api/v1/live/guide") return Response.json(guide(url.searchParams));

    const response = await transport(request);
    if (!response.ok) return response;
    if (path === "/api/v1/me") {
      const me = await response.json();
      return Response.json({ ...me, profile: { ...me.profile, picture: null } });
    }
    if (path === "/api/v1/home") return Response.json(home(await response.json()));
    if (downloadSizes && path === "/api/v1/devices") {
      const data = await response.json();
      const devices = ["iPhone · Bosh app", "iPad · Bosh app"].map((name) => data.devices.find((d) => d.name === name));
      if (devices.some((device) => !device))
        throw new Error("Missing the demo iPhone or iPad for the Downloads capture");
      return Response.json({ ...data, devices });
    }
    if (downloadSizes && path === "/api/v1/conversions") {
      const { downloads } = await response.json();
      const sample = downloads.find((item) => item.state === "on_device");
      const queued = downloads.find((item) => item.state === "queued");
      if (!sample || !queued) throw new Error("Missing a downloaded or queued item for the Downloads capture");
      const season = episodes.map(({ show, ...episode }, index) => ({
        ...sample,
        ...episode,
        bytes: downloadSizes[index],
        collected: Date.now() - 30 * 60_000,
      }));
      return Response.json({ downloads: [...season, queued], others: [] });
    }
    if (downloadSizes) {
      const episode = episodes.find(({ work }) => path === `/api/v1/works/${work}`);
      if (episode) {
        return Response.json({
          ...(await response.json()),
          title: episode.title,
          show: episode.show,
          backdrop: train.backdrop,
        });
      }
    }
    if (path === `/api/v1/shows/${showId}`) {
      const show = await response.json();
      return Response.json({
        ...show,
        ...train,
        seasons: show.seasons.map((season) => ({ ...season, poster: trainPoster })),
        next: { ...show.next, title: "Night Service" },
      });
    }
    if (path === `/api/v1/shows/${showId}/seasons/1`) {
      const season = await response.json();
      return Response.json({
        ...season,
        poster: trainPoster,
        episodes: season.episodes.map((episode, index) => ({
          ...episode,
          title: episodes[index].title,
          still: train.backdrop,
          summary: null,
        })),
      });
    }
    return response;
  };
}
