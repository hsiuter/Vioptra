// Writes the licence texts of everything that ends up in the installer: node licenses.mjs <output>
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const cargo = (...a) => execFileSync("cargo", a, { encoding: "utf8", maxBuffer: 1 << 28 });
const target = "x86_64-pc-windows-msvc";
const used = new Set(cargo("tree", "--locked", "-p", "vioptra-app", "-p", "vioptra-source", "-e", "normal", "--target", target,
  "--prefix", "none", "--format", "{p}").split("\n").map((l) => l.split(" ").slice(0, 2).join(" ")));
const parts = JSON.parse(cargo("metadata", "--locked", "--format-version", "1", "--filter-platform", target)).packages
  .filter((p) => p.source && used.has(`${p.name} v${p.version}`))
  .map((p) => ({ name: `${p.name} ${p.version}`, license: p.license, url: `https://crates.io/crates/${p.name}/${p.version}`, dir: dirname(p.manifest_path), authors: p.authors }));
for (const n of ["vue", "@vue/runtime-dom", "@vue/runtime-core", "@vue/reactivity", "@vue/shared", "@tauri-apps/api"]) {
  const store = join("app", "node_modules", ".pnpm", "node_modules", n), direct = join("app", "node_modules", n);
  const dir = existsSync(direct) ? direct : store, p = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  parts.push({ name: `${n} ${p.version}`, license: p.license, url: `https://www.npmjs.com/package/${n}/v/${p.version}`, dir, authors: [] });
}

// Packages that leave their licence out; from their repositories, and WebView2's own from its NuGet package.
const webview = ["licenses/webview2-com.txt"];
const extra = {
  "alloc-stdlib": ["licenses/alloc-stdlib.txt"], qrcodegen: ["licenses/qrcodegen.txt"], "webview2-com": webview,
  "webview2-com-macros": webview, "webview2-com-sys": [...webview, "licenses/webview2-loader.txt"],
};
const texts = new Map(), bare = [];
for (const p of parts) {
  const files = readdirSync(p.dir, { withFileTypes: true }).filter((f) => f.isFile() && /^(licen[sc]e|copying|copyright|notice|unlicense)/i.test(f.name)).map((f) => join(p.dir, f.name));
  if (!files.length) files.push(...(extra[p.name.split(" ")[0]] ?? []));
  if (!files.length) bare.push(p.name);
  for (const f of files) {
    const t = readFileSync(f, "utf8").replace(/\r\n/g, "\n").trim();
    texts.set(t, [...(texts.get(t) ?? []), p.name]);
  }
}
const line = "=".repeat(80);
writeFileSync(process.argv[2], `Vioptra contains the software below. The licence texts follow the list. The source code of each part is
at its address. Programs written in Rust also contain the Rust standard library
(https://github.com/rust-lang/rust), Copyright (c) The Rust Project Contributors, MIT OR Apache-2.0.

${parts.map((p) => `${p.name}  (${p.license})\n    ${p.url}${bare.includes(p.name) && p.authors.length ? `\n    ${p.authors.map((a) => a.replace(/ *<.*>/, "")).join(", ")}` : ""}`).join("\n")}

${[...texts].map(([t, who]) => `${line}\n${who.join(", ")}\n${line}\n\n${t}\n`).join("\n")}`);
console.log(`${parts.length} parts, ${texts.size} texts; without a text of their own: ${bare.join(", ") || "none"}`);
