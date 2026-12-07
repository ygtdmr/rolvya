import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, readFile, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditDist } from "./verify-dist.mjs";
import { createHash } from "node:crypto";
const ICON = "rolvya-app-icon.0123456789ab.svg";
const iconSource = await readFile(
  new URL("../../../assets/brand/rolvya-app-icon.svg", import.meta.url),
);
export const STRICT_CSP =
  "default-src 'none'; script-src 'self'; style-src 'self'; style-src-attr 'none'; img-src 'self'; font-src 'self'; connect-src 'self'; worker-src 'self'; manifest-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'";
const sri = (text) =>
  `sha384-${createHash("sha384").update(text).digest("base64")}`;
const APP = "app.abcdefgh.js",
  CSS = "app.abcdefgh.css",
  CHUNK = "chunk-Ab12_cd3.js",
  FONT = "font-Ab12_cd3.woff2";
async function writeHtml(root, { csp = STRICT_CSP, extra = "" } = {}) {
  const code = await readFile(join(root, APP), "utf8");
  const css = await readFile(join(root, CSS), "utf8");
  await writeFile(
    join(root, "index.html"),
    `<!doctype html><html><head><meta http-equiv="Content-Security-Policy" content="${csp}"><link rel="icon" type="image/svg+xml" href="/${ICON}"><script type="module" crossorigin src="/${APP}" integrity="${sri(code)}"></script><link rel="stylesheet" crossorigin href="/${CSS}" integrity="${sri(css)}"></head><body><div id="root"></div>${extra}</body></html>`,
  );
}
async function validDist(root) {
  await writeFile(join(root, ICON), iconSource);
  await writeFile(
    join(root, APP),
    `const load=()=>import("./${CHUNK}");export{load};`,
  );
  await writeFile(join(root, CHUNK), "export const page=1;");
  await writeFile(
    join(root, CSS),
    `@font-face{font-family:Inter;src:url(/${FONT}) format("woff2")}a{color:red}`,
  );
  await writeFile(join(root, FONT), "wOF2");
  await writeHtml(root);
  await writeFile(
    join(root, "sw.js"),
    `const s=["/","/index.html","/${APP}","/${CSS}","/${FONT}","/${ICON}"];`,
  );
  await writeFile(
    join(root, "manifest.webmanifest"),
    JSON.stringify({
      id: "/",
      scope: "/",
      start_url: "/",
      name: "Rolvya — Connected Control",
      icons: [{ src: `/${ICON}`, sizes: "any", type: "image/svg+xml" }],
    }),
  );
  return APP;
}
async function withDist(check) {
  const root = await mkdtemp(join(tmpdir(), "rolvya-dist-"));
  try {
    await validDist(root);
    await check(root);
  } finally {
    await rm(root, { recursive: true });
  }
}
test("accepts entry, chunks, one stylesheet and fonts", () =>
  withDist(async (root) => {
    const report = await auditDist(root);
    assert.equal(report.files.length, 8);
    assert.deepEqual(report.chunks, [CHUNK]);
  }));
test("rejects demo simulation code in a production distribution", () =>
  withDist(async (root) => {
    await writeFile(
      join(root, CHUNK),
      'export const page=1;const k="rolvya.sim.v2";',
    );
    await assert.rejects(auditDist(root), /demo simulation code/);
    const report = await auditDist(root, { demo: true });
    assert.deepEqual(report.chunks, [CHUNK]);
  }));
test("rejects a second stylesheet", () =>
  withDist(async (root) => {
    await writeFile(join(root, "app.zzzzzzzz.css"), "a{}");
    await assert.rejects(auditDist(root), /stylesheet/);
  }));
test("rejects a source map", () =>
  withDist(async (root) => {
    await writeFile(
      join(root, CHUNK),
      "export const page=1;\n//# sourceMappingURL=chunk.js.map",
    );
    await assert.rejects(auditDist(root), /source map/);
  }));
for (const [name, css] of [
  ["https URL", "a{background:url(https://cdn.invalid/x.png)}"],
  ["protocol-relative URL", "a{background:url(//cdn.invalid/x.png)}"],
  ["data URL", "a{background:url(data:image/png;base64,AAAA)}"],
  ["@import", '@import "https://cdn.invalid/x.css";'],
])
  test(`rejects an external URL in CSS: ${name}`, () =>
    withDist(async (root) => {
      await writeFile(join(root, CSS), css);
      await writeHtml(root);
      await assert.rejects(auditDist(root), /external|stylesheet URL/);
    }));
test("rejects an external URL in a JS import", () =>
  withDist(async (root) => {
    await writeFile(
      join(root, CHUNK),
      'import "https://cdn.invalid/x.js";export const page=1;',
    );
    await assert.rejects(auditDist(root), /external JS import/);
  }));
test("accepts a constant template-literal chunk import", () =>
  withDist(async (root) => {
    await writeFile(
      join(root, APP),
      "const load=()=>import(`./" + CHUNK + "`);export{load};",
    );
    await writeHtml(root);
    const report = await auditDist(root);
    assert.deepEqual(report.chunks, [CHUNK]);
  }));
test("rejects a computed dynamic import", () =>
  withDist(async (root) => {
    await writeFile(
      join(root, APP),
      "const n='x';const load=()=>import(`./chunk-${n}.js`);import(\"./" +
        CHUNK +
        '");export{load};',
    );
    await writeHtml(root);
    await assert.rejects(auditDist(root), /external JS import/);
  }));
for (const extra of [
  "<style>a{color:red}</style>",
  '<p style="color:red">x</p>',
])
  test(`rejects inline style in index.html: ${extra}`, () =>
    withDist(async (root) => {
      await writeHtml(root, { extra });
      await assert.rejects(auditDist(root), /inline style/);
    }));
test("rejects a chunk not reachable from the entry", () =>
  withDist(async (root) => {
    await writeFile(join(root, "chunk-orphan_12.js"), "export const x=1;");
    await assert.rejects(auditDist(root), /unreachable chunk/);
  }));
for (const code of [
  "eval('1');export const page=1;",
  "new Function('return 1');export const page=1;",
  "importScripts('/x.js');export const page=1;",
])
  test(`rejects runtime code evaluation in a chunk: ${code.slice(0, 16)}`, () =>
    withDist(async (root) => {
      await writeFile(join(root, CHUNK), code);
      await assert.rejects(auditDist(root), /evaluation|constructor/);
    }));
test("requires integrity on the entry script and the stylesheet link", () =>
  withDist(async (root) => {
    await writeFile(join(root, APP), `const load=()=>import("./${CHUNK}");`);
    await assert.rejects(auditDist(root), /integrity/);
    await writeHtml(root);
    await writeFile(
      join(root, CSS),
      `@font-face{font-family:Inter;src:url(/${FONT}) format("woff2")}a{color:blue}`,
    );
    await assert.rejects(auditDist(root), /integrity/);
  }));
for (const csp of [
  STRICT_CSP.replace("style-src 'self'", "style-src 'self' 'unsafe-inline'"),
  STRICT_CSP.replace("font-src 'self'", "font-src https://cdn.invalid"),
  STRICT_CSP.replace("; form-action 'none'", ""),
])
  test(`requires the exact CSP string: ${csp.slice(-40)}`, () =>
    withDist(async (root) => {
      await writeHtml(root, { csp });
      await assert.rejects(auditDist(root), /CSP/);
    }));
test("service worker lists the entry, stylesheet, fonts and brand files", () =>
  withDist(async (root) => {
    await writeFile(
      join(root, "sw.js"),
      `const s=["/","/index.html","/${APP}","/${ICON}"];`,
    );
    await assert.rejects(auditDist(root), /SW/);
  }));
test("browser-valid unusual script endings and unclosed scripts cannot bypass inventory", async () => {
  const root = await mkdtemp(join(tmpdir(), "rolvya-dist-"));
  try {
    await validDist(root);
    const html = await readFile(join(root, "index.html"), "utf8");
    for (const extra of [
      "<script>globalThis.unapproved = true;</script\t\n bar>",
      "<script>globalThis.unapproved = true;</script extra>",
      "<script>globalThis.unapproved = true;",
      '<noscript><p title="</noscript><script src=evil.js></script>">',
    ]) {
      await writeFile(join(root, "index.html"), html + extra);
      await assert.rejects(auditDist(root), /one external module script/);
    }
  } finally {
    await rm(root, { recursive: true });
  }
});
test("CSP metadata must be in head before the executable script", async () => {
  const root = await mkdtemp(join(tmpdir(), "rolvya-dist-"));
  try {
    await validDist(root);
    const html = await readFile(join(root, "index.html"), "utf8");
    const boundary = html.indexOf("<script");
    const meta = html.slice(0, boundary);
    const script = html.slice(boundary);
    for (const moved of [
      `<head>${script}${meta}</head>`,
      `<head>${script}</head><body>${meta}</body>`,
    ]) {
      await writeFile(join(root, "index.html"), moved);
      await assert.rejects(auditDist(root), /CSP/);
    }
  } finally {
    await rm(root, { recursive: true });
  }
});
for (const extra of [
  "vendor.js",
  "extra.mjs",
  "app.abcdefgh.js.map",
  "font.woff2",
  "font-abc.ttf",
  "chunk.js",
  "icon.svg",
])
  test(`distribution rejects unexpected ${extra}`, async () => {
    const root = await mkdtemp(join(tmpdir(), "rolvya-dist-"));
    try {
      await validDist(root);
      await writeFile(join(root, extra), "unapproved");
      await assert.rejects(auditDist(root));
    } finally {
      await rm(root, { recursive: true });
    }
  });

test("brand images must be byte-identical, inert reviewed sources", async () => {
  const root = await mkdtemp(join(tmpdir(), "rolvya-dist-"));
  const brandDir = await mkdtemp(join(tmpdir(), "rolvya-brand-"));
  try {
    await validDist(root);
    await writeFile(
      join(root, ICON),
      Buffer.concat([iconSource, Buffer.from(" ")]),
    );
    await assert.rejects(auditDist(root), /differs from source/);
    await writeFile(join(root, "rolvya-unknown.abcdefgh.svg"), iconSource);
    await assert.rejects(auditDist(root), /without reviewed source|differs/);
    const active =
      '<svg xmlns="http://www.w3.org/2000/svg"><a href="https://x.invalid"/></svg>';
    await rm(join(root, "rolvya-unknown.abcdefgh.svg"));
    await writeFile(join(root, ICON), active);
    await writeFile(join(brandDir, "rolvya-app-icon.svg"), active);
    await assert.rejects(auditDist(root, { brandDir }), /active or external/);
  } finally {
    await rm(root, { recursive: true });
    await rm(brandDir, { recursive: true });
  }
});
test("language catalogs are content-addressed string maps the app requests", async () => {
  const root = await mkdtemp(join(tmpdir(), "rolvya-dist-"));
  try {
    const app = await validDist(root);
    const text = JSON.stringify({ "nav.projects": "Projeler" });
    const digest = createHash("sha256").update(text).digest("hex").slice(0, 12);
    const file = `locale-tr.${digest}.json`;
    await writeFile(join(root, file), text);
    const sw = await readFile(join(root, "sw.js"), "utf8");
    await writeFile(join(root, "sw.js"), sw + `const l=["/${file}"];`);
    await assert.rejects(auditDist(root), /unreferenced catalog/);
    await writeFile(join(root, "locale-tr.000000000000.json"), text);
    await assert.rejects(auditDist(root), /hash mismatch/);
    await rm(join(root, "locale-tr.000000000000.json"));
    const bad = JSON.stringify({ k: { nested: true } });
    const badFile = `locale-de.${createHash("sha256").update(bad).digest("hex").slice(0, 12)}.json`;
    await writeFile(join(root, badFile), bad);
    await assert.rejects(auditDist(root), /flat string map/);
    assert.ok(app);
  } finally {
    await rm(root, { recursive: true });
  }
});
