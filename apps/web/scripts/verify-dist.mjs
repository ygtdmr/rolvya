import { pathToFileURL } from "node:url";
import { readdir, lstat, readFile } from "node:fs/promises";
import { basename, join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";
import { gzipSync, brotliCompressSync } from "node:zlib";
import { parse } from "acorn";
import { parse as parseHtml } from "parse5";
const fail = (message) => {
  throw Error(`Distribution contract: ${message}`);
};
async function inventory(root, prefix = "") {
  const out = [];
  for (const name of await readdir(join(root, prefix))) {
    const relative = prefix ? `${prefix}/${name}` : name;
    const stat = await lstat(join(root, relative));
    if (stat.isSymbolicLink()) fail(`symlink ${relative}`);
    if (stat.isDirectory()) out.push(...(await inventory(root, relative)));
    else if (stat.isFile()) out.push(relative);
    else fail(`special file ${relative}`);
  }
  return out.sort();
}
const BRAND_DIR = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../../../assets/brand",
);
const BRAND_FILE = /^(rolvya-[a-z]+(?:-[a-z]+)*)\.[\w-]{8,}\.svg$/;
const LOCALE_FILE = /^locale-(tr|de|es|fr|ru|ar|ja)\.([0-9a-f]{12})\.json$/;
/**
 * Brand images must be the reviewed hand-converted SVGs, byte for byte, and
 * inert: no script, event handler, foreign content or external reference.
 */
async function auditBrand(root, file, brandDir) {
  const name = BRAND_FILE.exec(file)?.[1];
  const bytes = await readFile(join(root, file));
  if (bytes.length > 64 * 1024) fail(`oversized brand image ${file}`);
  let original;
  try {
    original = await readFile(join(brandDir, `${name}.svg`));
  } catch {
    fail(`brand image without reviewed source ${file}`);
  }
  if (!bytes.equals(original)) fail(`brand image differs from source ${file}`);
  const text = bytes.toString("utf8");
  if (
    /<script\b|<foreignObject\b|\son[a-z]+\s*=|(?:xlink:)?href\s*=\s*["'](?!#)|url\(\s*["']?(?!#)|<!ENTITY|@import/i.test(
      text,
    )
  )
    fail(`active or external content in brand image ${file}`);
}
/** Language catalogs: content-addressed, flat string maps, no markup authority. */
async function auditLocale(root, file) {
  const [, , digest] = LOCALE_FILE.exec(file);
  const text = await readFile(join(root, file), "utf8");
  if (Buffer.byteLength(text) > 256 * 1024) fail(`oversized catalog ${file}`);
  if (createHash("sha256").update(text).digest("hex").slice(0, 12) !== digest)
    fail(`catalog hash mismatch ${file}`);
  let value;
  try {
    value = JSON.parse(text);
  } catch {
    fail(`catalog is not JSON ${file}`);
  }
  if (
    !value ||
    typeof value !== "object" ||
    Array.isArray(value) ||
    Object.values(value).some((v) => typeof v !== "string" || v.length > 2000)
  )
    fail(`catalog must be a flat string map ${file}`);
}
/** ADR 0051: the exact production policy, also emitted by vite.config.ts. */
export const STRICT_CSP =
  "default-src 'none'; script-src 'self'; style-src 'self'; style-src-attr 'none'; img-src 'self'; font-src 'self'; connect-src 'self'; worker-src 'self'; manifest-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'";
const ENTRY = /^app\.[\w-]{8,}\.js$/;
const STYLESHEET = /^app\.[\w-]{8,}\.css$/;
const CHUNK = /^chunk-[\w-]{8,}\.js$/;
const FONT = /^font-[\w-]{8,}\.woff2$/;
const LIMITS = {
  entry: 1 << 20,
  chunk: 1 << 20,
  css: 512 << 10,
  font: 256 << 10,
};
const sri = (text) =>
  `sha384-${createHash("sha384").update(text).digest("base64")}`;
/**
 * Parses one script and returns the chunk files it imports. Fails on runtime
 * code evaluation and on any import that is not a sibling content-hashed chunk.
 */
function auditScript(file, code) {
  if (/sourceMappingURL/.test(code)) fail(`source map reference in ${file}`);
  const imports = [];
  const stack = [parse(code, { ecmaVersion: "latest", sourceType: "module" })];
  const target = (source) => {
    // Rolldown writes chunk imports as constant template literals.
    const value =
      source?.type === "Literal"
        ? source.value
        : source?.type === "TemplateLiteral" && source.expressions.length === 0
          ? source.quasis[0]?.value.cooked
          : null;
    const name = typeof value === "string" ? value.replace(/^\.?\//, "") : "";
    if (!CHUNK.test(name) && !ENTRY.test(name))
      fail(`external JS import ${String(value)} in ${file}`);
    imports.push(name);
  };
  while (stack.length) {
    const node = stack.pop();
    if (!node || typeof node !== "object") continue;
    if (
      node.type === "ImportDeclaration" ||
      node.type === "ImportExpression" ||
      node.type === "ExportAllDeclaration" ||
      (node.type === "ExportNamedDeclaration" && node.source)
    )
      target(node.source);
    if (
      node.type === "CallExpression" &&
      ["eval", "importScripts"].includes(node.callee?.name)
    )
      fail(`runtime code loading/evaluation in ${file}`);
    if (
      node.type === "NewExpression" &&
      ["Function", "Worker", "SharedWorker"].includes(node.callee?.name)
    )
      fail(`unapproved executable constructor in ${file}`);
    for (const value of Object.values(node)) {
      if (Array.isArray(value)) stack.push(...value);
      else if (value && typeof value === "object") stack.push(value);
    }
  }
  return imports;
}
/** The stylesheet may reference only same-origin self-hosted fonts. */
function auditStylesheet(css, fonts) {
  if (/sourceMappingURL/.test(css)) fail("source map reference in stylesheet");
  if (/@import\b/i.test(css)) fail("external stylesheet @import");
  const urls = [...css.matchAll(/url\(\s*(['"]?)([^'")]*)\1\s*\)/gi)].map(
    (m) => m[2],
  );
  for (const url of urls) {
    const name = url.replace(/^\.?\//, "");
    if (!url.startsWith("#") && !(FONT.test(name) && fonts.includes(name)))
      fail(`external or unknown stylesheet URL ${url}`);
  }
  return urls
    .filter((u) => !u.startsWith("#"))
    .map((u) => u.replace(/^\.?\//, ""));
}
/**
 * Markers of the demo build's simulated controller. A production
 * distribution must hold none: the simulation exists only behind __DEMO__.
 */
const SIMULATION_MARKERS = ["rolvya.sim.", "owner@rolvya.demo"];

export async function auditDist(
  root,
  { brandDir = BRAND_DIR, demo = basename(resolve(root)) === "dist-demo" } = {},
) {
  const files = await inventory(root);
  if (files.length < 5 || files.length > 128)
    fail("distribution must hold 5 to 128 files");
  const entries = files.filter((f) => ENTRY.test(f));
  const stylesheets = files.filter((f) => STYLESHEET.test(f));
  const chunks = files.filter((f) => CHUNK.test(f));
  const fonts = files.filter((f) => FONT.test(f));
  const brand = files.filter((f) => BRAND_FILE.test(f));
  const locales = files.filter((f) => LOCALE_FILE.test(f));
  if (stylesheets.length !== 1) fail("exactly one stylesheet required");
  if (entries.length !== 1 || !files.includes("sw.js"))
    fail("exactly one hashed entry JS and one standalone sw.js required");
  const [app] = entries,
    [stylesheet] = stylesheets;
  for (const file of files)
    if (
      ![
        "index.html",
        "manifest.webmanifest",
        "sw.js",
        app,
        stylesheet,
      ].includes(file) &&
      ![...chunks, ...fonts, ...brand, ...locales].includes(file)
    )
      fail(`unapproved asset ${file}`);
  for (const file of brand) await auditBrand(root, file, brandDir);
  for (const file of locales) await auditLocale(root, file);
  const read = (f) => readFile(join(root, f));
  const [html, sw, manifestText] = await Promise.all(
    ["index.html", "sw.js", "manifest.webmanifest"].map((f) =>
      readFile(join(root, f), "utf8"),
    ),
  );
  if (Buffer.byteLength(html) > 40000) fail("HTML exceeds bounded shell size");
  const scripts = new Map();
  for (const file of [app, ...chunks]) {
    const bytes = await read(file);
    if (bytes.length > (file === app ? LIMITS.entry : LIMITS.chunk))
      fail(`script exceeds the bounded audit size ${file}`);
    scripts.set(file, bytes.toString("utf8"));
  }
  const cssText = (await read(stylesheet)).toString("utf8");
  if (Buffer.byteLength(cssText) > LIMITS.css) fail("stylesheet too large");
  for (const file of fonts)
    if ((await read(file)).length > LIMITS.font) fail(`font too large ${file}`);
  // Every chunk must be reachable from the entry through static or dynamic imports.
  const reached = new Set([app]);
  const queue = [app];
  while (queue.length) {
    const file = queue.pop();
    for (const next of auditScript(file, scripts.get(file))) {
      if (!scripts.has(next)) fail(`import of missing chunk ${next}`);
      if (!reached.has(next)) {
        reached.add(next);
        queue.push(next);
      }
    }
  }
  for (const chunk of chunks)
    if (!reached.has(chunk)) fail(`unreachable chunk ${chunk}`);
  if (!demo)
    for (const [file, code] of scripts)
      if (SIMULATION_MARKERS.some((m) => code.includes(m)))
        fail(`demo simulation code in production script ${file}`);
  const usedFonts = auditStylesheet(cssText, fonts);
  for (const font of fonts)
    if (!usedFonts.includes(font)) fail(`unreferenced font ${font}`);
  // Inert parsing with the same noscript rules as a JS-enabled browser.
  const nodes = [],
    pending = [
      parseHtml(html, { scriptingEnabled: true, sourceCodeLocationInfo: true }),
    ];
  while (pending.length) {
    const node = pending.pop();
    if (node.tagName) nodes.push(node);
    pending.push(...(node.childNodes ?? []));
    if (node.content) pending.push(node.content);
  }
  const attributes = (node) =>
    Object.fromEntries((node.attrs ?? []).map((a) => [a.name, a.value]));
  const rels = (node) =>
    (attributes(node).rel ?? "").toLowerCase().split(/\s+/);
  if (
    nodes.some(
      (node) => node.tagName === "style" || "style" in attributes(node),
    )
  )
    fail("inline style element or attribute");
  const tags = nodes.filter((node) => node.tagName === "script");
  if (
    tags.length !== 1 ||
    tags[0].childNodes.some((node) => (node.value ?? "").trim())
  )
    fail("one external module script, no inline script");
  const attrs = attributes(tags[0]);
  if (
    attrs.src !== "/" + app ||
    attrs.type !== "module" ||
    attrs.integrity !== sri(scripts.get(app))
  )
    fail("broken entry reference or integrity");
  const links = nodes.filter(
    (node) => node.tagName === "link" && rels(node).includes("stylesheet"),
  );
  if (
    links.length !== 1 ||
    attributes(links[0]).href !== "/" + stylesheet ||
    attributes(links[0]).integrity !== sri(cssText)
  )
    fail("broken stylesheet reference or integrity");
  const metas = nodes.filter(
    (node) =>
      node.tagName === "meta" &&
      attributes(node)["http-equiv"]?.toLowerCase() ===
        "content-security-policy",
  );
  const first = Math.min(
    tags[0].sourceCodeLocation?.startOffset ?? 0,
    links[0].sourceCodeLocation?.startOffset ?? 0,
  );
  if (
    metas.length !== 1 ||
    metas[0].parentNode?.tagName !== "head" ||
    !(metas[0].sourceCodeLocation?.startOffset < first)
  )
    fail("CSP must be in head before executable content");
  if (attributes(metas[0]).content !== STRICT_CSP)
    fail("CSP differs from the ADR 0051 policy");
  if (
    /__SHELL_PATHS__|__CACHE_NAME__|importScripts|\beval\s*\(/.test(sw) ||
    [app, stylesheet, ...fonts, ...brand, ...locales].some(
      (f) => !sw.includes(`"/${f}"`),
    )
  )
    fail("invalid standalone SW version/static inventory");
  // Every catalog must be one the application actually requests.
  const allCode = [...scripts.values()].join("\n");
  for (const file of locales)
    if (!allCode.includes(`/${file}`)) fail(`unreferenced catalog ${file}`);
  const manifest = JSON.parse(manifestText);
  if (
    manifest.id !== "/" ||
    manifest.start_url !== "/" ||
    manifest.scope !== "/" ||
    manifest.name !== "Rolvya — Connected Control" ||
    !Array.isArray(manifest.icons)
  )
    fail("invalid scoped manifest");
  // Owner-approved app-icon tile only, as a reviewed brand file.
  if (
    manifest.icons.length !== 1 ||
    manifest.icons.some(
      (icon) =>
        typeof icon?.src !== "string" ||
        !/^\/rolvya-app-icon\./.test(icon.src) ||
        !brand.includes(icon.src.slice(1)) ||
        icon.type !== "image/svg+xml" ||
        icon.sizes !== "any",
    )
  )
    fail("manifest icon must be the reviewed app-icon tile");
  const icons = nodes.filter(
    (node) => node.tagName === "link" && rels(node).includes("icon"),
  );
  if (icons.length !== 1 || attributes(icons[0]).href !== manifest.icons[0].src)
    fail("favicon must be the reviewed app-icon tile");
  const entryCode = scripts.get(app);
  return {
    files,
    entry: app,
    stylesheet,
    chunks,
    fonts,
    brand,
    locales,
    entryGzipBytes: gzipSync(entryCode).length,
    stylesheetGzipBytes: gzipSync(cssText).length,
    chunkGzipBytes: Object.fromEntries(
      chunks.map((c) => [c, gzipSync(scripts.get(c)).length]),
    ),
    brotliEntryBytes: brotliCompressSync(entryCode).length,
    brandIcons:
      "favicon and manifest icon byte-identical to assets/brand; installability still needs a real browser check",
  };
}
if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href)
  console.log(
    JSON.stringify(
      await auditDist(
        process.env.DIST_DIR ??
          (process.argv[2] && !process.argv[2].startsWith("--")
            ? process.argv[2]
            : "dist"),
      ),
      null,
      2,
    ),
  );
