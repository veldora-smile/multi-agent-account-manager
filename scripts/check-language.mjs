// Stack v0.5.63 language guard.
// Fails when: EN/ID/ZH locale key parity breaks, an EN/ID display
// value contains Chinese (zh may), placeholders differ, a literal
// t()/tHtml() key is missing
// from the locale maps, or a literal tr()/tr_fmt()/tr_static() key is
// missing from the Rust ui_strings table (which would show the raw
// key — often Chinese — in the UI).
import { readFileSync, readdirSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const CJK = /[\u4e00-\u9fff]/;
let failures = 0;
const fail = (msg) => {
  failures += 1;
  console.error(`FAIL ${msg}`);
};

function parseLocale(file) {
  const src = readFileSync(join(root, file), "utf8");
  const map = new Map();
  const re = /^\s*("(?:[^"\\]|\\.)*"):\s*("(?:[^"\\]|\\.)*"),?$/gm;
  for (const m of src.matchAll(re)) {
    const key = JSON.parse(m[1]);
    if (map.has(key)) fail(`${file}: duplicate key ${JSON.stringify(key)}`);
    map.set(key, JSON.parse(m[2]));
  }
  return map;
}

const en = parseLocale("src/locales/en.ts");
const id = parseLocale("src/locales/id.ts");
const zh = parseLocale("src/locales/zh.ts");
for (const key of en.keys()) if (!id.has(key)) fail(`id.ts missing key ${JSON.stringify(key)}`);
for (const key of id.keys()) if (!en.has(key)) fail(`en.ts missing key ${JSON.stringify(key)}`);
for (const key of en.keys()) if (!zh.has(key)) fail(`zh.ts missing key ${JSON.stringify(key)}`);
for (const key of zh.keys()) if (!en.has(key)) fail(`en.ts missing zh key ${JSON.stringify(key)}`);
const placeholders = (s) => [...s.matchAll(/\{(\d+)\}/g)].map((m) => m[1]).sort().join(",");
for (const [key, value] of en) {
  if (CJK.test(value)) fail(`en.ts value contains Chinese: ${JSON.stringify(key)} -> ${JSON.stringify(value)}`);
  if (!value) fail(`en.ts empty value: ${JSON.stringify(key)}`);
  if (placeholders(value) !== placeholders(id.get(key) ?? ""))
    fail(`placeholder mismatch EN/ID: ${JSON.stringify(key)}`);
}
for (const [key, value] of id) {
  if (CJK.test(value)) fail(`id.ts value contains Chinese: ${JSON.stringify(key)} -> ${JSON.stringify(value)}`);
  if (!value) fail(`id.ts empty value: ${JSON.stringify(key)}`);
}
// zh: Chinese allowed; values must exist and placeholders must match.
for (const [key, value] of zh) {
  if (!value) fail(`zh.ts empty value: ${JSON.stringify(key)}`);
  if (placeholders(value) !== placeholders(en.get(key) ?? ""))
    fail(`placeholder mismatch EN/ZH: ${JSON.stringify(key)}`);
}

// Literal t()/tHtml() keys in the frontend must exist in both maps.
const mainTs = readFileSync(join(root, "src/main.ts"), "utf8");
const tKeys = new Set();
for (const m of mainTs.matchAll(/\bt(?:Html)?\(\s*("(?:[^"\\]|\\.)*")/g)) {
  tKeys.add(JSON.parse(m[1]));
}
for (const key of tKeys) {
  if (!en.has(key) || !id.has(key) || !zh.has(key)) fail(`main.ts t() key missing from locales: ${JSON.stringify(key)}`);
}

// Rust table: keys + EN/ID columns.
const uiStrings = readFileSync(join(root, "src-tauri/src/ui_strings.rs"), "utf8");
const tableKeys = new Set();
for (const m of uiStrings.matchAll(/^\s*\("((?:[^"\\]|\\.)*)", "((?:[^"\\]|\\.)*)", "((?:[^"\\]|\\.)*)"\),$/gm)) {
  const [key, enVal, idVal] = [m[1], m[2], m[3]].map((s) => JSON.parse(`"${s}"`));
  if (tableKeys.has(key)) fail(`ui_strings duplicate key ${JSON.stringify(key)}`);
  tableKeys.add(key);
  if (CJK.test(enVal)) fail(`ui_strings EN contains Chinese: ${JSON.stringify(key)}`);
  if (CJK.test(idVal)) fail(`ui_strings ID contains Chinese: ${JSON.stringify(key)}`);
}

// Literal tr()/tr_fmt()/tr_static() keys across the Rust backend.
const rustDir = join(root, "src-tauri/src");
let trCalls = 0;
for (const file of readdirSync(rustDir).filter((f) => f.endsWith(".rs"))) {
  const src = readFileSync(join(rustDir, file), "utf8");
  for (const m of src.matchAll(/\btr(?:_fmt|_static)?\(\s*("(?:[^"\\]|\\.)*")/g)) {
    trCalls += 1;
    const key = JSON.parse(m[1]);
    if (!tableKeys.has(key)) fail(`${file}: tr() key missing from ui_strings table: ${JSON.stringify(key)}`);
  }
}

console.log(
  `language guard: en=${en.size} id=${id.size} zh=${zh.size} t-keys=${tKeys.size} table=${tableKeys.size} tr-calls=${trCalls} failures=${failures}`
);
process.exit(failures ? 1 : 0);
