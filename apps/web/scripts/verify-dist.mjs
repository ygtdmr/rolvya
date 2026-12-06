import { pathToFileURL } from "node:url";
import { readdir, lstat, readFile } from "node:fs/promises";
import { join, extname, dirname, resolve } from "node:path";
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
const LOCALE_FILE = /^locale-(tr|de|es|ja)\.([0-9a-f]{12})\.json$/;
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
export async function auditDist(root, { brandDir = BRAND_DIR } = {}) {
  const files = await inventory(root);
  if (files.some((f) => extname(f).toLowerCase() === ".css"))
    fail("emitted CSS stylesheet");
  const executable = files.filter((f) => /\.(?:[cm]?js)$/i.test(f));
  const apps = executable.filter((f) => /^app\.[\w-]{8,}\.js$/.test(f));
  if (executable.length !== 2 || apps.length !== 1 || !files.includes("sw.js"))
    fail("exactly one hashed app JS and one standalone sw.js required");
  const app = apps[0];
  const brand = files.filter((f) => BRAND_FILE.test(f));
  const locales = files.filter((f) => LOCALE_FILE.test(f));
  for (const file of files)
    if (
      !["index.html", "manifest.webmanifest", "sw.js", app].includes(file) &&
      !brand.includes(file) &&
      !locales.includes(file)
    )
      fail(`unapproved asset ${file}`);
  for (const file of brand) await auditBrand(root, file, brandDir);
  for (const file of locales) await auditLocale(root, file);
  const [html, code, sw, manifestText] = await Promise.all(
    ["index.html", app, "sw.js", "manifest.webmanifest"].map((f) =>
      readFile(join(root, f), "utf8"),
    ),
  );
  if (Buffer.byteLength(code) > 4 * 1024 * 1024)
    fail("application JS exceeds the bounded audit size");
  if (Buffer.byteLength(html) > 40000) fail("HTML exceeds bounded shell size");
  // Inert parsing with the same noscript rules as a JS-enabled browser. There
  // is no execution or resource loader; regex and scripting-disabled DOMs can
  // miss executable tags that the production browser sees.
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
  if (
    /unsafe-inline|unsafe-eval/i.test(html) ||
    nodes.some(
      (node) =>
        node.tagName === "style" ||
        (node.tagName === "link" &&
          (attributes(node).rel ?? "")
            .toLowerCase()
            .split(/\s+/)
            .includes("stylesheet")),
    ) ||
    /sourceMappingURL/.test(code)
  )
    fail("inline style/script policy, external stylesheet, or source map");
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
    attrs.integrity !==
      `sha384-${createHash("sha384").update(code).digest("base64")}`
  )
    fail("broken app reference or integrity");
  const metas = nodes.filter(
    (node) =>
      node.tagName === "meta" &&
      attributes(node)["http-equiv"]?.toLowerCase() ===
        "content-security-policy",
  );
  if (
    metas.length !== 1 ||
    metas[0].parentNode?.tagName !== "head" ||
    !(
      metas[0].sourceCodeLocation?.startOffset <
      tags[0].sourceCodeLocation?.startOffset
    )
  )
    fail("CSP must be in head before executable content");
  const policy = attributes(metas[0]).content;
  if (
    !policy ||
    /unsafe-inline|unsafe-eval/.test(policy) ||
    !policy.includes("style-src-attr 'none'") ||
    !policy.includes("connect-src 'self'") ||
    !policy.includes("object-src 'none'")
  )
    fail("missing strict CSP");
  const css = [];
  const stack = [parse(code, { ecmaVersion: "latest", sourceType: "module" })];
  while (stack.length) {
    const node = stack.pop();
    if (!node || typeof node !== "object") continue;
    if (
      [
        "ImportDeclaration",
        "ImportExpression",
        "ExportAllDeclaration",
      ].includes(node.type) ||
      (node.type === "ExportNamedDeclaration" && node.source)
    )
      fail("external JS chunk/import");
    if (
      node.type === "CallExpression" &&
      ["eval", "importScripts"].includes(node.callee?.name)
    )
      fail("runtime code loading/evaluation");
    if (
      node.type === "NewExpression" &&
      ["Function", "Worker", "SharedWorker"].includes(node.callee?.name)
    )
      fail("unapproved executable constructor");
    const text =
      node.type === "Literal" && typeof node.value === "string"
        ? node.value
        : node.type === "TemplateLiteral" && node.expressions.length === 0
          ? node.quasis.map((q) => q.value.cooked).join("")
          : null;
    if (text !== null) {
      if (text.startsWith("/*rv-style-v1*/")) css.push(text);
      if (
        /data:(?:image|font|application\/(?:font|x-font))|<svg\b|d09GMg|d09GRg|PHN2Zy/i.test(
          text,
        )
      )
        fail("embedded font/icon payload");
    }
    for (const value of Object.values(node)) {
      if (Array.isArray(value)) stack.push(...value);
      else if (value && typeof value === "object") stack.push(value);
    }
  }
  if (css.length !== 1 || !css[0].includes(".rv-app"))
    fail("missing single compiled application stylesheet");
  const cssHash = createHash("sha256").update(css[0]).digest("base64");
  if (!policy.includes(`'sha256-${cssHash}'`))
    fail("style hash does not authorize actual compiled CSS");
  if (
    /__SHELL_PATHS__|__CACHE_NAME__|importScripts|\beval\s*\(/.test(sw) ||
    !sw.includes(app) ||
    [...brand, ...locales].some((f) => !sw.includes(`"/${f}"`))
  )
    fail("invalid standalone SW version/static inventory");
  // Every catalog must be one the application actually requests.
  for (const file of locales)
    if (!code.includes(`/${file}`)) fail(`unreferenced catalog ${file}`);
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
    (node) =>
      node.tagName === "link" &&
      (attributes(node).rel ?? "").toLowerCase().split(/\s+/).includes("icon"),
  );
  if (icons.length !== 1 || attributes(icons[0]).href !== manifest.icons[0].src)
    fail("favicon must be the reviewed app-icon tile");
  return {
    files,
    jsBytes: Buffer.byteLength(code),
    gzipBytes: gzipSync(code).length,
    brotliBytes: brotliCompressSync(code).length,
    cssBytes: Buffer.byteLength(css[0]),
    cssHash,
    brand,
    locales,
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
