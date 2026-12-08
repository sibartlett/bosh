import { execFileSync } from "node:child_process";

// Each page's lastmod is the date of the newest commit to what it ships. It's left out without
// a full git checkout: a shallow clone would date every page to its newest commit.
const unshipped = [":(top,exclude,glob)**/*.test.*", ":(top,exclude,glob)**/*.md"];
const pages = [
  { path: "/", sources: ["site/src", "site/public/assets", ":(top,exclude)site/src/pages/sitemap.xml.js"] },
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

function lastModified(sources) {
  try {
    if (git("rev-parse", "--is-shallow-repository") !== "false") return undefined;
    const pathspecs = sources.map((source) => (source.startsWith(":") ? source : `:(top)${source}`));
    const date = git("log", "-1", "--format=%cs", "--", ...pathspecs, ...unshipped);
    return /^\d{4}-\d{2}-\d{2}$/.test(date) ? date : undefined;
  } catch {
    return undefined;
  }
}

export function GET({ site }) {
  const urls = pages.map(({ path, sources }) => {
    const date = lastModified(sources);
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
