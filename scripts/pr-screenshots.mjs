// Publish an inspected directory of PNGs. Only the Screenshots section belongs to this script.
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

const heading = /^## Screenshots[ \t]*(?:\r?\n|(?![\s\S]))[\s\S]*?(?=^#{1,2}[ \t]|(?![\s\S]))/m;
const devices = { desktop: "Desktop", phone: "Phone", tv: "TV" };
const file = /^(before|after)-(desktop|phone|tv)-([a-z0-9]+(?:-[a-z0-9]+)*)\.png$/;
const asset = /!\[([^\]]+)\]\((https:\/\/github\.com\/user-attachments\/assets\/[a-f0-9-]+)\)/gi;
const acronyms = /\b(?:api|dns|https?|id|ip|qr|rtl|tls|tmdb|tv|url)\b/gi;

// The public website has no TV layout. The client, its demo and the mockup do, and the
// client shows text the server writes.
const client = /^(?:(?:web|demo|mockups)|crates\/[^/]+\/(?:src|locales))\//;
export const siteOnly = (paths) =>
  paths.some((path) => path.startsWith("site/")) && !paths.some((path) => client.test(path));
export const changedPaths = (base, head) =>
  execFileSync("git", ["diff", "--no-renames", "--name-only", "-z", base + "..." + head], {
    encoding: "utf8",
    maxBuffer: 32 * 1024 * 1024,
  })
    .split("\0")
    .filter(Boolean);
const requiredViews = (site) => (site ? ["desktop", "phone"] : Object.keys(devices));
const altText = (name) => name.slice(0, -4).replaceAll("-", " ");
const imagesIn = (body) => new Map(Array.from(body.matchAll(asset), (m) => [m[1], m[2]]));

// Blank comments and code out, keeping every position. A comment left open at the start of a
// line hides the rest of the text.
const hidden = /```[\s\S]*?```|`[^`\n]*`|<!--[\s\S]*?-->|^ {0,3}<!--(?![\s\S]*?-->)[\s\S]*/gm;
const uncommented = (body) => body.replace(hidden, (text) => text.replace(/[^\n]/g, " "));
const sectionIn = (body) => uncommented(body).match(heading);

function readPng(path) {
  const data = readFileSync(path);
  if (data.length > 10_000_000 || data.subarray(0, 8).toString("hex") !== "89504e470d0a1a0a")
    throw Error("Check PNG format and size for " + path);
  return data;
}

export function captures(dir, site) {
  const states = new Map();
  for (const entry of readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    if (entry.name === ".DS_Store") continue;
    const match = file.exec(entry.name);
    if (!match || !entry.isFile()) throw Error("Unexpected screenshot entry " + entry.name);
    const [, side, view, state] = match;
    if (!states.has(state)) states.set(state, {});
    (states.get(state)[view] ??= { state, view })[side] = entry.name;
  }
  const rows = [];
  let complete = false;
  for (const [state, shots] of [...states].sort(([a], [b]) => a.localeCompare(b))) {
    const group = Object.keys(devices).flatMap((view) => shots[view] ?? []);
    const paired = group.some((row) => row.before);
    for (const { view, before, after } of group)
      if (!after || (paired && !before)) throw Error("Missing comparison for " + view + " " + state);
    complete ||= paired && requiredViews(site).every((view) => shots[view]);
    rows.push(...group);
  }
  if (!complete) throw Error("Include a before and after comparison of one state on " + requiredViews(site).join(", "));
  // The change can leave a device or a state alone. Leaving every pair alone means a wrong build.
  const same = rows.map(({ before, after }) => {
    const image = readPng(resolve(dir, after));
    return !before || readPng(resolve(dir, before)).equals(image);
  });
  if (same.every(Boolean)) throw Error("Before and after are the same in every comparison");
  return rows;
}

function title(state) {
  return state
    .replace(/^\d+-/, "")
    .replaceAll("-", " ")
    .replace(/^./, (c) => c.toUpperCase())
    .replace(acronyms, (word) => word.toUpperCase());
}

export function gallery(rows, urls = new Map()) {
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
  const parts = ["## Screenshots", "Waiting for the owner.", table([first])];
  for (const [view, label] of Object.entries(devices)) {
    const group = rows.filter((row) => row !== first && row.view === view);
    if (group.length)
      parts.push(
        "<details>\n<summary>" + label + " comparisons and states</summary>\n\n" + table(group) + "\n\n</details>",
      );
  }
  return parts.join("\n\n") + "\n\n";
}

// A draft can still be waiting for its screenshots. Publishing them marks it ready.
export function screenshotError(pr, site) {
  if (pr?.draft || !pr?.labels?.some((label) => label.name === "visible")) return;
  const body = sectionIn(pr.body ?? "")?.[0] ?? "";
  // gh can save a partial edit. Pending batches still contain local file names.
  if (/!\[(?:before|after) [^\]]+\]\((?:before|after)-/.test(body))
    return "Some screenshots still point at local files. Finish publishing the complete set.";
  const images = imagesIn(body);
  for (const alt of images.keys()) {
    if (!alt.startsWith("before desktop ")) continue;
    const state = alt.slice("before desktop ".length);
    if (
      requiredViews(site).every((view) => {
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
  const found = sectionIn(body);
  if (!found) throw Error("Add a ## Screenshots heading to the pull request");
  return body.slice(0, found.index) + content + body.slice(found.index + found[0].length);
}

const run = (args, options) => execFileSync("gh", args, { encoding: "utf8", ...options });
const plain = (body) => body.replaceAll("\r", "").trim();
const history =
  "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name)" +
  "{pullRequest(number:$number){userContentEdits(first:2){nodes{id diff}}}}}";

const changed = () => Error("Pull request changed or uploads incomplete. Check the description.");

export function publish(number, dir, rows, head, gh = run) {
  const repo = gh(["repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner"]).trim();
  const [owner, name] = repo.split("/");
  const variables = ["-f", "owner=" + owner, "-f", "name=" + name, "-F", "number=" + number];
  const read = () => {
    const pr = JSON.parse(gh(["pr", "view", number, "-R", repo, "--json", "body,headRefOid,state"]));
    if (pr.state !== "OPEN" || pr.headRefOid !== head)
      throw Error("Check out the open pull request's current head first");
    return pr.body;
  };
  // Every saved description, newest first. GitHub's diff is the whole text.
  const versions = () =>
    JSON.parse(
      gh(["api", "graphql", "-f", "query=" + history, ...variables]),
    ).data.repository.pullRequest.userContentEdits.nodes.map(({ id, diff }) => ({ id, text: plain(diff) }));
  const edit = (input, files = []) =>
    gh(["pr", "edit", number, "-R", repo, "--body-file", "-", ...files.flatMap((file) => ["--attach", file])], {
      cwd: dir,
      input,
    });
  const names = rows.flatMap(({ before, after }) => (before ? [before, after] : [after]));
  const urls = new Map();
  for (let i = 0; i < names.length; i += 50) {
    const batch = names.slice(i, i + 50);
    let body = read();
    const [newest] = versions();
    let failed;
    try {
      edit(replaceSection(body, gallery(rows, urls)), batch);
    } catch (err) {
      // gh still saves the description when some uploads fail.
      failed = err;
      if (versions()[0]?.id === newest?.id) throw err;
    }
    const uploaded = imagesIn(sectionIn(read())?.[0] ?? "");
    for (const file of batch) if (uploaded.has(altText(file))) urls.set(file, uploaded.get(altText(file)));
    // gh uploads before it saves, so ours can replace an edit made in between. Put that edit
    // back, and any other that lands while we do.
    let based = plain(body);
    for (;;) {
      const [saved, replaced] = versions();
      if (saved?.text !== plain(replaceSection(body, gallery(rows, urls)))) throw failed ?? changed();
      if (!replaced || replaced.text === based) break;
      // Only the Screenshots section differed, which is ours.
      if (plain(replaceSection(replaced.text, gallery(rows, urls))) === saved.text) break;
      based = saved.text;
      body = replaced.text;
      edit(replaceSection(body, gallery(rows, urls)));
    }
    if (failed || batch.some((file) => !urls.has(file))) throw failed ?? changed();
  }
  if (plain(sectionIn(read())?.[0] ?? "") !== plain(gallery(rows, urls))) throw changed();
  return urls.size;
}

if (import.meta.main) {
  const [number, dir, ...flags] = process.argv.slice(2);
  if (!/^\d+$/.test(number) || !dir || flags.some((flag) => flag !== "--publish"))
    throw Error("Usage: bun scripts/pr-screenshots.mjs PR DIRECTORY [--publish]");
  const base = run(["pr", "view", number, "--json", "baseRefName", "--jq", ".baseRefName"]).trim();
  execFileSync("git", ["fetch", "--quiet", "origin", base]);
  const site = siteOnly(changedPaths("origin/" + base, "HEAD"));
  const rows = captures(dir, site);
  for (const state of new Set(rows.map((row) => row.state))) {
    const missing = requiredViews(site).filter((view) => !rows.some((row) => row.state === state && row.view === view));
    if (missing.length) console.error("Not captured: " + state + " on " + missing.join(", "));
  }
  if (flags.length) {
    const head = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
    console.log("Verified " + publish(number, resolve(dir), rows, head) + " screenshots.");
    run(["pr", "ready", number]);
  } else console.log(gallery(rows));
}
