#!/usr/bin/env bun
// Adapted from Pley's scripts/check-spelling.mjs
// (https://github.com/pley-media-server/pley), Copyright (c) 2026 the Pley
// authors, AGPL-3.0-only; changed for Bosh's name, file names with any
// characters, and fences of tildes or more than three backticks.
//
// Bosh's English is American. This finds British spellings in the words
// people read most: the docs, the apps' English words and the unreleased
// changelog lines. Code, addresses and quoted names are left out, as they
// keep the spelling of what they name (XMLTV's <programme>, for one).
//
//   bun scripts/check-spelling.mjs          lists what it finds, and fails if anything
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const british = [
  "colour(s|ed|ing|ful|less)?",
  "favourite(s|d)?",
  "behaviour(s|al)?",
  "honour(s|ed|ing)?",
  "favour(s|ed|ing|able)?",
  "flavour(s|ed)?",
  "neighbour(s|ing)?",
  "humour",
  "centr(e|es|ed|ing)",
  "metre(s)?",
  "litre(s)?",
  "theatre(s)?",
  "fibre(s)?",
  "licence(s|d)?",
  "defence",
  "offence",
  "cancell(ed|ing)",
  "programme(s|'s)?",
  "catalogue(s|d)?",
  "grey(s|ed)?",
  "(label|travel|model|signal|level|channel|fuel|total)l(ed|ing)",
  "analys(e|ed|ing|er)",
  "judgement(s)?",
  "ageing",
  "practis(e|ed|ing)",
  "spelt",
  "learnt",
  "whilst",
  "artefact(s)?",
  "analogue",
  "enquir(y|ies)",
  "(un|re)?(organ|recogn|custom|priorit|minim|maxim|optim|normal|initial|serial|synchron|util|summar|categor|author|sanit|personal|memor|standard|visual|real|final|capital|local|canonical|parenthes|quant|item)is(e|ed|es|ing|ation|ations|er|ers|able)",
];
const word = new RegExp(`\\b(${british.join("|")})\\b`, "gi");
// Code, link targets, tags, quoted names and addresses keep their spelling.
const kept = /(`[^`]*`|\]\([^)]*\)|<\/?[A-Za-z][^>]*>|"[A-Za-z0-9_./-]*"|'[A-Za-z0-9_./-]+'|https?:\/\/\S+)/g;

// -z, so a name with characters outside ASCII comes as it is, not quoted.
const files = execFileSync("git", ["ls-files", "-z"], { encoding: "utf8" })
  .split("\0")
  .filter(
    (f) =>
      (f.endsWith(".md") && !/(^|\/)LICENSE/.test(f)) ||
      /(^|\/)locales\/en(\/[^/]+)?\.json$/i.test(f) ||
      /(^|\/)res\/values\/strings[^/]*\.xml$/.test(f) ||
      /(^|\/)resource\.language\.en_gb\/strings\.po$/.test(f) ||
      /(^|\/)Localizable\.xcstrings$/.test(f),
  );

const found = [];
for (const file of files) {
  const lines = readFileSync(file, "utf8").split("\n");
  // The open code fence, if any: closed only by the same character, at least
  // as many times, and nothing after it (CommonMark).
  let fence = null;
  for (const [i, line] of lines.entries()) {
    // A changelog's released sections are history, as they were written.
    if (file.endsWith("CHANGELOG.md") && /^## \[(?!Unreleased)/.test(line)) break;
    const marker = /^\s*(`{3,}|~{3,})(.*)$/.exec(line);
    // A backtick fence's info string holds no backticks; with one, the line
    // starts an inline code span, not a fence.
    if (marker && !(marker[1][0] === "`" && !fence && marker[2].includes("`"))) {
      const [, run, rest] = marker;
      if (!fence) fence = run;
      else if (run[0] === fence[0] && run.length >= fence.length && rest.trim() === "") fence = null;
      continue;
    }
    if (fence) continue;
    let text = line;
    // In the apps' words, only what people read: values, not keys or names.
    if (file.endsWith(".json")) text = [...line.matchAll(/:\s*"((?:[^"\\]|\\.)*)"/g)].map((m) => m[1]).join(" ");
    else if (file.endsWith(".xml")) text = [...line.matchAll(/>([^<]+)</g)].map((m) => m[1]).join(" ");
    else if (file.endsWith(".po"))
      text = line.startsWith("#")
        ? line
        : [...line.matchAll(/^(?:msgid |msgstr )?"((?:[^"\\]|\\.)*)"$/g)].map((m) => m[1]).join(" ");
    // A String Catalog's keys are its English words.
    else if (file.endsWith(".xcstrings"))
      text = [...line.matchAll(/^ {4}"((?:[^"\\]|\\.)*)" : \{$/g)].map((m) => m[1]).join(" ");
    for (const m of text.replace(kept, " ").matchAll(word)) found.push(`${file}:${i + 1}: ${m[0]}`);
  }
}

if (found.length) {
  console.error(found.join("\n"));
  console.error(
    `\n${found.length} British spellings. Bosh's English is American: color, favorite, center, license, canceled, program, -ize.`,
  );
  process.exit(1);
}
console.log(`Spelling: ${files.length} files, all American.`);
