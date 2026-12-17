import { getCollection } from "astro:content";
import { execFileSync } from "node:child_process";

// Each page's lastmod is the date of the newest commit to what it ships. It's left out without
// a full git checkout: a shallow clone would date every page to its newest commit.
const unshipped = ["**/*.test.*", "**/testing.*", "**/testSetup.*", "**/*.md", "demo/prepare-media.ts"].map(
  (pattern) => `:(top,exclude,glob)${pattern}`,
);
const siteSources = [
  "site/src/layouts",
  "site/src/components",
  "site/src/styles/site.css",
  "site/public/assets",
  "site/public/favicon.ico",
  "site/astro.config.mjs",
  "site/package.json",
  "site/bun.lock",
];
const pages = [
  {
    path: "/",
    sources: ["site/src/pages/index.astro", "site/src/scripts", ...siteSources],
  },
  {
    path: "/features/",
    sources: ["site/src/pages/features.astro", "site/src/styles/features.css", ...siteSources],
  },
  {
    path: "/features/checklist/",
    sources: [
      "site/src/pages/features/checklist.astro",
      "site/src/data/feature-checklist.ts",
      "site/src/styles/checklist.css",
      ...siteSources,
    ],
  },
  {
    path: "/demo/",
    sources: [
      "demo",
      "web/src",
      "web/vite.config.ts",
      "web/package.json",
      "web/bun.lock",
      "site/scripts/assemble-demo.mjs",
    ],
  },
];

const git = (...args) => execFileSync("git", args, { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();

function fullClone() {
  try {
    return git("rev-parse", "--is-shallow-repository") === "false";
  } catch {
    return false;
  }
}

function lastModified(sources) {
  try {
    const pathspecs = sources.map((source) => (source.startsWith(":") ? source : `:(top)${source}`));
    const date = git("log", "-1", "--format=%cs", "--", ...pathspecs, ...unshipped);
    return /^\d{4}-\d{2}-\d{2}$/.test(date) ? date : undefined;
  } catch {
    return undefined;
  }
}

export async function GET({ site }) {
  const guides = await getCollection("docs", ({ data }) => !data.draft);
  // Starlight also builds a sitemap index. Keep the existing robots.txt endpoint
  // complete, without assigning guide dates from unrelated site changes.
  const docs = guides.map(({ id }) => ({ path: "/" + id + "/" }));
  const dated = fullClone();
  const urls = [...pages, ...docs].map(({ path, sources }) => {
    const date = dated && sources && lastModified(sources);
    const lastmod = date ? `<lastmod>${date}</lastmod>` : "";
    return `  <url><loc>${new URL(path, site).href}</loc>${lastmod}</url>`;
  });
  const body = [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
    ...urls,
    "</urlset>",
    "",
  ].join("\n");
  return new Response(body, { headers: { "Content-Type": "application/xml" } });
}
