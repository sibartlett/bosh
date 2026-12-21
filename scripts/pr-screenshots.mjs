// Publish an inspected directory of PNGs. Only the Screenshots section belongs to this script.
import { execFileSync } from "node:child_process";
import { readdirSync, openSync, readSync, fstatSync, closeSync } from "node:fs";
import { resolve } from "node:path";

const section = /^## Screenshots[ \t]*\r?\n[\s\S]*?(?=^#{1,2}[ \t]|(?![\s\S]))/m;
const devices = { desktop: "Desktop", phone: "Phone", tv: "TV" };
const file = /^(before|after)-(desktop|phone|tv)-([a-z0-9]+(?:-[a-z0-9]+)*)\.png$/;
const asset = /!\[([^\]]+)\]\((https:\/\/github\.com\/user-attachments\/assets\/[a-f0-9-]+)\)/gi;

const requiredViews = (site) => (site ? ["desktop", "phone"] : Object.keys(devices));
const altText = (name) => name.slice(0, -4).replaceAll("-", " ");
const imagesIn = (body) => new Map(Array.from(body.matchAll(asset), (m) => [m[1], m[2]]));

function checkPng(path) {
  const fd = openSync(path, "r");
  try {
    const signature = Buffer.alloc(8);
    readSync(fd, signature);
    if (fstatSync(fd).size > 10_000_000 || signature.toString("hex") !== "89504e470d0a1a0a")
      throw Error("Check PNG format and size for " + path);
  } finally {
    closeSync(fd);
  }
}

export function captures(dir, site) {
  const states = new Map();
  const views = requiredViews(site);
  for (const entry of readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    if (entry.name === ".DS_Store") continue;
    const match = file.exec(entry.name);
    if (!match || !entry.isFile()) throw Error("Unexpected screenshot entry " + entry.name);
    const [, side, device, state] = match;
    if (!views.includes(device)) throw Error("Unexpected device in " + entry.name);
    checkPng(resolve(dir, entry.name));
    if (!states.has(state)) states.set(state, {});
    states.get(state)[side + "-" + device] = entry.name;
  }
  const rows = [];
  for (const [state, files] of states) {
    const paired = Object.keys(files).some((key) => key.startsWith("before-"));
    for (const view of views) {
      const before = files["before-" + view],
        after = files["after-" + view];
      if (!after || (paired && !before)) throw Error("Missing comparison for " + view + " " + state);
      rows.push({ state, view, before, after });
    }
  }
  if (!rows.some((row) => row.before)) throw Error("Include at least one before and after comparison");
  return rows;
}

function title(state) {
  return state
    .replace(/^\d+-/, "")
    .replaceAll("-", " ")
    .replace(/^./, (c) => c.toUpperCase());
}

export function gallery(rows, urls = new Map(), site = false) {
  const image = (name) => "![" + altText(name) + "](" + (urls.get(name) ?? name) + ")";
  const table = (group) =>
    [
      "| View | Before | After |",
      "| --- | --- | --- |",
      ...group.map(
        ({ state, view, before, after }) =>
          `| ${title(state)} · ${devices[view]} | ${before ? image(before) : "New state"} | ${image(after)} |`,
      ),
    ].join("\n");
  const first = rows.find((row) => row.before);
  const parts = [
    "## Screenshots",
    site ? "Waiting for the owner. Site only." : "Waiting for the owner.",
    table([first]),
  ];
  for (const [view, label] of Object.entries(devices)) {
    const group = rows.filter((row) => row !== first && row.view === view);
    if (group.length)
      parts.push(
        "<details>\n<summary>" + label + " comparisons and states</summary>\n\n" + table(group) + "\n\n</details>",
      );
  }
  return parts.join("\n\n") + "\n\n";
}

export function screenshotError(pr) {
  if (!pr?.labels?.some((label) => label.name === "visible")) return;
  const body = pr.body?.replace(/<!--[\s\S]*?-->/g, "").match(section)?.[0] ?? "";
  // gh can save a partial edit. Pending batches still contain local file names.
  if (/!\[(?:before|after) [^\]]+\]\((?:before|after)-/.test(body))
    return "Some screenshots still point at local files. Finish publishing the complete set.";
  const images = imagesIn(body);
  const views = requiredViews(body.includes("Site only."));
  for (const alt of images.keys()) {
    if (!alt.startsWith("before desktop ")) continue;
    const state = alt.slice("before desktop ".length);
    if (
      views.every((view) => {
        const before = images.get("before " + view + " " + state);
        const after = images.get("after " + view + " " + state);
        return before && after && before !== after;
      })
    )
      return;
  }
  return "Visible changes need published before and after screenshots. Run bun scripts/pr-screenshots.mjs.";
}

export function replaceSection(body, content) {
  if (!section.test(body)) throw Error("Add a ## Screenshots heading to the pull request");
  return body.replace(section, () => content);
}

function publish(number, dir, rows, site) {
  const gh = (...args) => execFileSync("gh", args, { encoding: "utf8" });
  const repo = gh("repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner").trim();
  const read = () => JSON.parse(gh("pr", "view", number, "-R", repo, "--json", "body,headRefOid,state"));
  let pr = read();
  const head = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
  if (pr.state !== "OPEN" || pr.headRefOid !== head)
    throw Error("Check out the open pull request's current head first");
  const names = rows.flatMap(({ before, after }) => (before ? [before, after] : [after]));
  const urls = new Map();
  for (let i = 0; i < names.length; i += 50) {
    const batch = names.slice(i, i + 50);
    const content = gallery(rows, urls, site);
    const input = replaceSection(pr.body, content);
    execFileSync(
      "gh",
      ["pr", "edit", number, "-R", repo, "--body-file", "-", ...batch.flatMap((name) => ["--attach", name])],
      { cwd: dir, input, stdio: ["pipe", "inherit", "inherit"] },
    );
    pr = read();
    const uploaded = imagesIn(pr.body.match(section)?.[0] ?? "");
    for (const name of batch) {
      const url = uploaded.get(altText(name));
      if (!url) throw Error("Missing upload for " + name);
      urls.set(name, url);
    }
    if (pr.headRefOid !== head || pr.body.trim() !== replaceSection(input, gallery(rows, urls, site)).trim())
      throw Error("Pull request changed or uploads incomplete. Check the description.");
  }
  console.log("Verified " + urls.size + " screenshots.");
}

if (import.meta.main) {
  const [number, dir, ...flags] = process.argv.slice(2);
  if (!/^\d+$/.test(number) || !dir || flags.some((f) => !["--site", "--publish"].includes(f)))
    throw Error("Usage: bun scripts/pr-screenshots.mjs PR DIRECTORY [--site] [--publish]");
  const site = flags.includes("--site");
  const rows = captures(dir, site);
  if (flags.includes("--publish")) publish(number, resolve(dir), rows, site);
  else console.log(gallery(rows, new Map(), site));
}
