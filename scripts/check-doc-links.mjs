import { readFileSync } from "node:fs";
import { posix as path } from "node:path";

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
    headings.set(file, ids);
    // The pull request template keeps its instructions in HTML comments.
    const source = read(file);
    const markdown = file === ".github/pull_request_template.md" ? source.replace(/<!--|-->/g, "") : source;
    Bun.markdown.render(markdown, {
      heading(text) {
        const base = text
          .toLowerCase()
          .replace(/[^\p{L}\p{M}\p{N}_ -]/gu, "")
          .replaceAll(" ", "-");
        let id = base;
        for (let n = 1; ids.has(id); n++) id = base + "-" + n;
        ids.add(id);
        return text;
      },
      link(text, { href }) {
        links.push([file, href]);
        return text;
      },
      image(text, { src }) {
        links.push([file, src]);
        return text;
      },
    });
  }

  for (const dir of instructions) {
    const agents = path.join(dir, "AGENTS.md");
    const claude = path.join(dir, "CLAUDE.md");
    if (!headings.has(agents)) errors.push("Missing " + agents);
    if (!headings.has(claude) || read(claude).trim() !== "@AGENTS.md")
      errors.push(claude + " must contain only @AGENTS.md");
  }

  for (const [file, href] of links) {
    // Published site routes are checked against the built site.
    if (/^(?:[a-z][a-z\d+.-]*:|\/\/)/i.test(href)) continue;
    if (file.startsWith("site/src/content/") && href.startsWith("/")) continue;
    const [url, fragment] = href.split(/#(.*)/s);
    try {
      const relative = decodeURIComponent(url.split("?")[0]);
      const dir = relative.startsWith("/") ? "." : path.dirname(file);
      const target = relative ? path.join(dir, relative).replace(/\/$/, "") : file;
      if (!targets.has(target)) errors.push(file + " links to missing path " + href);
      else if (fragment && headings.has(target) && !headings.get(target).has(decodeURIComponent(fragment)))
        errors.push(file + " links to missing heading " + href);
    } catch {
      errors.push(file + " has invalid link " + href);
    }
  }
  return errors;
}
