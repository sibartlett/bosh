// Words written into the code rather than the catalogs
// (specs/web.md#languages): every word people read comes from
// `src/locales`, through i18next's `t` or `Trans`.
//
// It finds words where people read them:
//  - text in JSX (`<p>Loading…</p>`);
//  - strings and template literals shown as JSX children, directly or
//    through `?:`, `&&`, `||` and `??` (`{busy ? "Saving…" : null}`);
//  - attributes people read (`aria-label`, `title`, `placeholder`, `alt`,
//    `label` and any prop named like them: `emptyLabel`, `message`…);
//  - object properties named like them (`{ label: "Movies" }`);
//  - anywhere else, a string that reads as a sentence: a capital, then a
//    lowercase word and a space, an apostrophe or punctuation ("Can't
//    reach…", "Try again", "Trying…").
//
// Not words: text with no letter ("·", "—", "4:05"), and the names in
// `allow` (the product's). A deliberate exception says why:
// `// eslint-disable-next-line bosh/no-literal-words -- a codec's name`.

const LETTER = /\p{L}/u;
const SENTENCE = /^\p{Lu}\p{Ll}*['’\s….!?:,]/u;

/** Attributes and props whose value people read. */
const WORDS_ATTRIBUTE =
  /^(aria-(label|description|roledescription|valuetext|placeholder)|title|placeholder|alt|label|what|message|hint|description|heading|caption|summary|text|confirm|noun)$|(Label|Title|Text|Message|Hint|Description|Placeholder|Caption|Heading|Summary)$/;

/** The parts of an expression that become its value, through choices. */
function values(node) {
  if (!node) return [];
  switch (node.type) {
    case "ConditionalExpression":
      return [...values(node.consequent), ...values(node.alternate)];
    case "LogicalExpression":
      return node.operator === "&&" ? values(node.right) : [...values(node.left), ...values(node.right)];
    case "TSAsExpression":
    case "TSSatisfiesExpression":
    case "TSNonNullExpression":
      return values(node.expression);
    case "ArrayExpression":
      return node.elements.flatMap(values);
    default:
      return [node];
  }
}

/** The text a literal or template literal shows, without what goes in. */
function textOf(node) {
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  if (node.type === "TemplateLiteral") return node.quasis.map((q) => q.value.cooked ?? "").join(" ");
  return null;
}

/** The name of a JSX attribute or an object property's key. */
function nameOf(node) {
  if (!node) return null;
  if (node.type === "JSXIdentifier" || node.type === "Identifier") return node.name;
  if (node.type === "JSXNamespacedName") return `${node.namespace.name}:${node.name.name}`;
  if (node.type === "Literal" && typeof node.value === "string") return node.value;
  return null;
}

export default {
  meta: {
    type: "problem",
    docs: { description: "Words people read come from the catalogs, never the code" },
    schema: [
      {
        type: "object",
        properties: { allow: { type: "array", items: { type: "string" } } },
        additionalProperties: false,
      },
    ],
    messages: {
      words: "“{{text}}”: words people read go in src/locales, through t or Trans (specs/web.md#languages).",
    },
  },
  create(context) {
    const allow = new Set(context.options[0]?.allow ?? []);
    const reported = new Set();
    const isWords = (text) => LETTER.test(text) && !allow.has(text.trim());
    const report = (node, text) => {
      if (reported.has(node)) return;
      reported.add(node);
      const shown = text.trim().replace(/\s+/g, " ");
      context.report({
        node,
        messageId: "words",
        data: { text: shown.length > 40 ? `${shown.slice(0, 39)}…` : shown },
      });
    };
    const check = (expression) => {
      for (const node of values(expression)) {
        const text = textOf(node);
        if (text !== null && isWords(text)) report(node, text);
      }
    };
    return {
      JSXText(node) {
        if (isWords(node.value)) report(node, node.value);
      },
      JSXExpressionContainer(node) {
        if (node.parent.type === "JSXElement" || node.parent.type === "JSXFragment") check(node.expression);
      },
      JSXAttribute(node) {
        const name = nameOf(node.name);
        if (!name || !WORDS_ATTRIBUTE.test(name) || !node.value) return;
        check(node.value.type === "JSXExpressionContainer" ? node.value.expression : node.value);
      },
      Property(node) {
        const name = nameOf(node.key);
        if (name && !node.computed && WORDS_ATTRIBUTE.test(name)) check(node.value);
      },
      "Literal, TemplateLiteral"(node) {
        const text = textOf(node);
        if (text === null || !SENTENCE.test(text) || allow.has(text.trim())) return;
        const parent = node.parent;
        // A type, a module's name, a key: not shown.
        if (
          parent.type === "TSLiteralType" ||
          parent.type === "ImportDeclaration" ||
          parent.type === "ExportNamedDeclaration" ||
          parent.type === "ExportAllDeclaration"
        )
          return;
        if (parent.type === "ImportExpression") return;
        if (parent.type === "Property" && parent.key === node) return;
        if (parent.type === "TemplateLiteral") return;
        report(node, text);
      },
    };
  },
};
