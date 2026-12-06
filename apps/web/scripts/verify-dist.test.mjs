import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, readFile, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditDist } from "./verify-dist.mjs";
test("an emitted CSS file or second executable is a hard distribution failure", async () => {
  const root = await mkdtemp(join(tmpdir(), "rolvya-dist-"));
  try {
    await writeFile(join(root, "extra.css"), "body{color:red}");
    await assert.rejects(auditDist(root), /CSS|stylesheet/);
  } finally {
    await rm(root, { recursive: true });
  }
});
import { createHash } from "node:crypto";
const ICON = "rolvya-app-icon.0123456789ab.svg";
const iconSource = await readFile(
  new URL("../../../assets/brand/rolvya-app-icon.svg", import.meta.url),
);
async function validDist(root) {
  const app = "app.abcdefgh.js",
    css = "/*rv-style-v1*/.rv-app{color:red}",
    code = `const css=${JSON.stringify(css)};`;
  await writeFile(join(root, ICON), iconSource);
  await writeFile(join(root, app), code);
  await writeFile(
    join(root, "index.html"),
    `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; connect-src 'self'; object-src 'none'; style-src-attr 'none'; style-src 'sha256-${createHash("sha256").update(css).digest("base64")}'"><link rel="icon" type="image/svg+xml" href="/${ICON}"><script type="module" src="/${app}" integrity="sha384-${createHash("sha384").update(code).digest("base64")}"></script>`,
  );
  await writeFile(
    join(root, "sw.js"),
    `const app='${app}';const s=["/${ICON}"];`,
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
  return app;
}
test("valid single-JS CSS/hash/SRI inventory passes recursively", async () => {
  const root = await mkdtemp(join(tmpdir(), "rolvya-dist-"));
  try {
    await validDist(root);
    assert.equal((await auditDist(root)).files.length, 5);
  } finally {
    await rm(root, { recursive: true });
  }
});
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
test("CSS mutation and broken SRI are rejected", async () => {
  const root = await mkdtemp(join(tmpdir(), "rolvya-dist-"));
  try {
    const app = await validDist(root);
    await writeFile(join(root, app), "const changed=true;");
    await assert.rejects(auditDist(root), /integrity/);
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
