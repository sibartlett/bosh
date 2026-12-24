// The demo's page as search engines read it, in step with the homepage's structured data (site/src/pages/index.astro).
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";

const read = (file: string) => readFileSync(new URL(file, import.meta.url), "utf8");

test("the page's structured data says what its own tags do", () => {
  const html = read("index.html");
  const node = JSON.parse(html.match(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/)![1]!);
  const canonical = html.match(/rel="canonical" href="([^"]+)"/)![1]!;
  expect(node).toMatchObject({
    "@type": "WebPage",
    url: canonical,
    name: html.match(/<title>([^<]+)</)![1],
    description: html.match(/name="description"\s+content="([^"]+)"/)![1],
  });
  const homepage = read("../site/src/pages/index.astro");
  const home = new URL("/", canonical).href;
  expect(homepage).toContain('"@id": `${home}#website`');
  expect(homepage).toContain("const appId = `${home}#app`");
  expect([node.isPartOf["@id"], node.about["@id"]]).toEqual([`${home}#website`, `${home}#app`]);
});
