// UnifyTerm's plugin protocol as TypeScript: src/plugins/schema.ts is made
// from src/plugins/schema.json, a copy of UnifyTerm's docs/plugin-schema.json
// (`ut plugin schema` prints the same). Copy a new one in, run
// `npm run schema`, and the page's types follow; what no longer fits stops
// `npm run check`. Both files are committed: CI has no ut.
import { readFileSync, writeFileSync } from "node:fs";
import { compile } from "json-schema-to-typescript";

const dir = new URL("../src/plugins/", import.meta.url);
const schema = JSON.parse(readFileSync(new URL("schema.json", dir), "utf8"));

// A schema that says nothing of its shape (Action's `input`, a stat's
// `value`) takes any JSON: `unknown`, not the empty object the compiler
// would make of it.
const SHAPE = ["type", "$ref", "anyOf", "oneOf", "allOf", "enum", "const", "properties", "items", "additionalProperties"];
const anyJson = (s) => s && typeof s === "object" && !Array.isArray(s) && !SHAPE.some((k) => k in s);
function mark(node) {
  if (Array.isArray(node)) return node.forEach(mark);
  if (!node || typeof node !== "object") return;
  for (const group of ["$defs", "properties"]) {
    for (const [k, v] of Object.entries(node[group] ?? {})) {
      if (anyJson(v)) node[group][k] = { ...v, tsType: "unknown" };
    }
  }
  for (const v of Object.values(node)) mark(v);
}
mark(schema);

const ts = await compile(schema, "Protocol", {
  bannerComment: `// Made by \`npm run schema\` from schema.json (UnifyTerm ${schema["x-ut"] ?? ""}): do not edit.`,
  additionalProperties: false,
  unreachableDefinitions: true,
  format: true,
});
writeFileSync(new URL("schema.ts", dir), ts);
console.log("src/plugins/schema.ts", ts.length, "bytes");
