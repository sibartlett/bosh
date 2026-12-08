import { execFileSync } from "node:child_process";

// Each page's lastmod is the date of the newest commit to its sources, or the build date outside a checkout.
const pages = [
  { path: "/", sources: ["site/src", "site/public/assets"] },
  { path: "/demo/", sources: ["demo", "web/src"] },
];

function lastModified(sources) {
  try {
    const args = ["log", "-1", "--format=%cs", "--", ...sources.map((source) => `:(top)${source}`)];
    const date = execFileSync("git", args, { encoding: "utf8" }).trim();
    if (date) return date;
  } catch {
    // Not a git checkout: fall through to the build date.
  }
  return new Date().toISOString().slice(0, 10);
}

export function GET({ site }) {
  const urls = pages.map(
    ({ path, sources }) =>
      `  <url><loc>${new URL(path, site).href}</loc><lastmod>${lastModified(sources)}</lastmod></url>`,
  );
  const body = [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
    ...urls,
    "</urlset>",
    "",
  ].join("\n");
  return new Response(body, { headers: { "Content-Type": "application/xml" } });
}
