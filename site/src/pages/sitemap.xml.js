import { execFileSync } from "node:child_process";

// Each page's lastmod is the date of the newest commit to its sources, left out outside a git checkout.
const tests = ":(top,exclude,glob)**/*.test.*";
const pages = [
  { path: "/", sources: ["site/src/pages/index.astro", "site/src/layouts", "site/src/styles", "site/public/assets"] },
  { path: "/demo/", sources: ["demo", "web/src", "site/scripts/assemble-demo.mjs", tests] },
];

function lastModified(sources) {
  const pathspecs = sources.map((source) => (source.startsWith(":") ? source : `:(top)${source}`));
  try {
    const date = execFileSync("git", ["log", "-1", "--format=%cs", "--", ...pathspecs], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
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
