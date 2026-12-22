import { readFileSync } from "node:fs";
import { posix as path } from "node:path";

const entities = { amp: "&", lt: "<", gt: ">", quot: '"' };
const decode = (html) =>
  html
    .replace(/&#(x[\da-f]+|\d+);/gi, (entity, n) => {
      const code = Number(n.replace(/^x/i, "0x"));
      return code > 0x10ffff ? entity : String.fromCodePoint(code);
    })
    .replace(/&(amp|lt|gt|quot);/g, (_, name) => entities[name]);

export function checkDocuments(files, read = (file) => readFileSync(file, "utf8")) {
  const errors = [];
  const targets = new Set(files);
  const instructions = new Set(["."]);
  const headings = new Map();
  const links = [];
  for (const file of files) {
    for (let dir = path.dirname(file); !targets.has(dir); dir = path.dirname(dir)) {
      targets.add(dir);
    }
    if (/^(AGENTS|CLAUDE)\.md$/.test(path.basename(file))) instructions.add(path.dirname(file));
    if (!/\.mdx?$/i.test(file)) continue;

    // Parse Markdown so examples in code blocks stay examples and reference links count.
    const ids = new Set();
    // Kept apart, so they don't change how repeated headings are numbered.
    const anchors = new Set();
    // The pull request template keeps its instructions in HTML comments.
    const source = read(file);
    const markdown = file === ".github/pull_request_template.md" ? source.replace(/<!--|-->/g, "") : source;
    // The rendered HTML resolves escapes and references, and includes links and anchors written as HTML.
    const found = [];
    let text = "";
    let link;
    new HTMLRewriter()
      .on("h1, h2, h3, h4, h5, h6", {
        element(heading) {
          text = "";
          heading.onEndTag(() => {
            const base = decode(text)
              .toLowerCase()
              .replace(/[^\p{L}\p{M}\p{N}_ -]/gu, "")
              .replaceAll(" ", "-");
            let id = base;
            for (let n = 1; ids.has(id); n++) id = base + "-" + n;
            ids.add(id);
          });
        },
        text(chunk) {
          text += chunk.text;
        },
      })
      .on("[id], a[name]", {
        element(target) {
          anchors.add(decode(target.getAttribute("id") ?? target.getAttribute("name")));
        },
      })
      .on("a[href], img[src]", {
        element(source) {
          link = { href: decode(source.getAttribute("href") ?? source.getAttribute("src")), text: "" };
          found.push(link);
        },
      })
      .on("a[href]", {
        text(chunk) {
          link.text += chunk.text;
        },
      })
      // Without the filter, a stray <title> or <style> would hide the rest of the page.
      .transform(Bun.markdown.html(markdown, { tagFilter: true }));
    headings.set(file, ids.union(anchors));
    // Bun reads a footnote with a one-word body as a link to that word.
    for (const { href, text } of found) {
      if (!(text.startsWith("^") && markdown.includes("[" + text + "]: " + href))) links.push({ file, href });
    }
  }

  for (const dir of instructions) {
    const agents = path.join(dir, "AGENTS.md");
    const claude = path.join(dir, "CLAUDE.md");
    if (!headings.has(agents)) errors.push("Missing " + agents);
    if (!headings.has(claude) || read(claude).trim() !== "@AGENTS.md")
      errors.push(claude + " must contain only @AGENTS.md");
  }

  for (const { file, href } of links) {
    if (/^(?:[a-z][a-z\d+.-]*:|\/\/)/i.test(href)) continue;
    const [url, fragment] = href.split(/#(.*)/s);
    const [encoded, query] = url.split("?");
    // Published site routes, which name no file, are checked against the built site.
    const route = href.startsWith("/") || (encoded && !/\.\w+$/.test(encoded));
    if (file.startsWith("site/src/content/") && route) continue;
    try {
      const relative = decodeURIComponent(encoded);
      const dir = relative.startsWith("/") ? "." : path.dirname(file);
      const target = relative ? path.join(dir, relative).replace(/\/$/, "") : file;
      if (!targets.has(target)) errors.push(file + " links to missing path " + href);
      // A link to a line of a document's source.
      else if (query === "plain=1" && /^L\d+(?:-L\d+)?$/.test(fragment)) continue;
      else if (fragment && headings.has(target) && !headings.get(target).has(decodeURIComponent(fragment)))
        errors.push(file + " links to missing heading " + href);
    } catch {
      errors.push(file + " has invalid link " + href);
    }
  }
  return errors;
}
