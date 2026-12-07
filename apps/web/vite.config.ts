import { defineConfig, type Plugin } from "vite";
import react, { reactCompilerPreset } from "@vitejs/plugin-react";
import babel from "@rolldown/plugin-babel";
import tailwindcss from "@tailwindcss/vite";
import { readFileSync, readdirSync, mkdirSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { resolve } from "node:path";
// @ts-expect-error Build-only JS module has a checked runtime contract.
import { licenseBanner } from "./scripts/licenses.mjs";
// @ts-expect-error Build-only JS module has adversarial path tests.
import { renderedPackages } from "./scripts/build-modules.mjs";
// @ts-expect-error Build-only JS module with its own tests.
import { STRICT_CSP } from "./scripts/verify-dist.mjs";
const hash = (value: string, algorithm = "sha256") =>
  createHash(algorithm).update(value).digest("base64");
export default defineConfig(({ mode, command }) => {
  const demo = mode === "demo";
  const base = process.cwd();
  const notices = licenseBanner(base).banner;
  // Owner-approved favicon and PWA icon: the light app-icon tile, shipped as
  // the hand-converted SVG itself (byte-identical to assets/brand).
  const appIcon = readFileSync(
    resolve(base, "../../assets/brand/rolvya-app-icon.svg"),
  );
  const appIconFile = `rolvya-app-icon.${createHash("sha256").update(appIcon).digest("hex").slice(0, 12)}.svg`;
  // Language catalogs other than the bundled English ship as separate JSON
  // files with content hashes, fetched on demand from the same origin.
  const catalogDir = resolve(base, "src/i18n/catalogs");
  const catalogs = Object.fromEntries(
    readdirSync(catalogDir)
      .filter((f) => /^[a-z]{2}\.json$/.test(f))
      .map((f) => {
        const text = JSON.stringify(
          JSON.parse(readFileSync(resolve(catalogDir, f), "utf8")),
        );
        const lang = f.slice(0, 2);
        const digest = createHash("sha256")
          .update(text)
          .digest("hex")
          .slice(0, 12);
        return [lang, { text, file: `locale-${lang}.${digest}.json` }];
      }),
  );
  const localeFiles = Object.fromEntries(
    Object.entries(catalogs).map(([lang, c]) => [
      lang,
      command === "build" ? "/" + c.file : `/locales/${lang}.json`,
    ]),
  );
  // ADR 0051: exact policy, checked byte for byte by scripts/verify-dist.mjs.
  const csp = STRICT_CSP;
  const headerCsp = `${csp}; frame-ancestors 'none'`;
  const policy: Plugin = {
    name: "rolvya-single-artifact",
    enforce: "post",
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const match = /^\/locales\/([a-z]{2})\.json$/.exec(req.url ?? "");
        const lang = match?.[1];
        if (!lang || !catalogs[lang]) return next();
        res.setHeader("Content-Type", "application/json");
        res.end(
          JSON.stringify(
            JSON.parse(
              readFileSync(resolve(catalogDir, `${lang}.json`), "utf8"),
            ),
          ),
        );
      });
    },
    buildStart() {
      for (const c of Object.values(catalogs))
        this.emitFile({ type: "asset", fileName: c.file, source: c.text });
      this.emitFile({ type: "asset", fileName: appIconFile, source: appIcon });
      const manifest = JSON.parse(
        readFileSync(resolve(base, "public/manifest.webmanifest"), "utf8"),
      );
      manifest.icons = [
        {
          src: "/" + appIconFile,
          sizes: "any",
          type: "image/svg+xml",
          purpose: "any",
        },
      ];
      this.emitFile({
        type: "asset",
        fileName: "manifest.webmanifest",
        source: JSON.stringify(manifest, null, 2) + "\n",
      });
    },
    transformIndexHtml: {
      order: "pre",
      handler() {
        return command === "build"
          ? [
              {
                tag: "meta",
                attrs: {
                  "http-equiv": "Content-Security-Policy",
                  content: csp,
                },
                injectTo: "head-prepend",
              },
              {
                tag: "link",
                attrs: {
                  rel: "icon",
                  type: "image/svg+xml",
                  href: "/" + appIconFile,
                },
                injectTo: "head",
              },
            ]
          : [];
      },
    },
    generateBundle: {
      order: "post",
      handler(_, bundle) {
        const files = Object.values(bundle);
        const entries = files.filter((f) => f.type === "chunk" && f.isEntry);
        const sheets = files.filter(
          (f) => f.type === "asset" && f.fileName.endsWith(".css"),
        );
        const entry = entries[0];
        const sheet = sheets[0];
        if (entries.length !== 1 || entry?.type !== "chunk")
          throw Error("Exactly one entry chunk is required");
        if (sheets.length !== 1 || sheet?.type !== "asset")
          throw Error("Exactly one stylesheet is required");
        const text = (f: (typeof files)[number]) =>
          f.type === "chunk" ? f.code : String(f.source);
        // Build-only provenance, outside the deployment directory. Track
        // rendered modules of every chunk rather than every npm lock entry.
        const modules = Object.assign(
          {},
          ...files.map((f) => (f.type === "chunk" ? f.modules : {})),
        );
        mkdirSync(resolve(base, ".artifacts"), { recursive: true });
        writeFileSync(
          resolve(
            base,
            `.artifacts/bundle-${demo ? "demo" : "production"}.json`,
          ),
          JSON.stringify({
            version: 1,
            application: entry.fileName,
            sha256: createHash("sha256").update(entry.code).digest("hex"),
            files: files
              .filter((f) => /\.(?:js|css|woff2)$/.test(f.fileName))
              .map((f) => ({
                name: f.fileName,
                sha256: createHash("sha256").update(text(f)).digest("hex"),
              }))
              .sort((a, b) => a.name.localeCompare(b.name, "en")),
            packages: renderedPackages(modules, base),
          }) + "\n",
        );
        const html = bundle["index.html"];
        if (html?.type !== "asset")
          throw Error("Missing HTML asset: " + Object.keys(bundle).join(","));
        let source = String(html.source);
        const pin = (pattern: RegExp, value: string) => {
          const next = source.replace(pattern, `$1 integrity="${value}">`);
          if (next === source) throw Error("Missing reference for SRI");
          source = next;
        };
        pin(
          new RegExp(`(<script\\b[^>]*src="/${entry.fileName}"[^>]*)>`),
          `sha384-${hash(entry.code, "sha384")}`,
        );
        pin(
          new RegExp(`(<link\\b[^>]*href="/${sheet.fileName}"[^>]*)>`),
          `sha384-${hash(text(sheet), "sha384")}`,
        );
        html.source = source;
        const version = createHash("sha256")
          .update(files.map((f) => f.fileName + text(f)).join("\0"))
          .digest("hex")
          .slice(0, 20);
        const sw = readFileSync(resolve(base, "public/sw.js"), "utf8")
          .replaceAll(
            "__CACHE_NAME__",
            `rolvya-shell-v1-${demo ? "demo" : "connected"}-${version}`,
          )
          .replace(
            "__SHELL_PATHS__",
            JSON.stringify([
              "/",
              "/index.html",
              "/" + entry.fileName,
              "/" + sheet.fileName,
              "/manifest.webmanifest",
              // Lazy route chunks, fonts, hashed brand images and language
              // catalogs, so every section renders offline in the chosen
              // language (ADR 0051).
              ...Object.keys(bundle)
                .filter((f) =>
                  /^(?:chunk-[\w-]{8,}\.js|font-[\w-]+\.woff2|(?:rolvya-[a-z-]+|locale-[a-z]{2})\.[\w-]{8,}\.(?:svg|json))$/.test(
                    f,
                  ),
                )
                .sort()
                .map((f) => "/" + f),
            ]),
          );
        this.emitFile({ type: "asset", fileName: "sw.js", source: sw });
      },
    },
  };
  return {
    publicDir: false,
    resolve: {
      // Radix's scroll lock would inject a <style> the strict CSP refuses.
      alias: {
        "react-style-singleton": resolve(
          base,
          "src/platform/style-singleton.ts",
        ),
      },
    },
    plugins: [
      react(),
      babel({ presets: [reactCompilerPreset()] }),
      tailwindcss(),
      policy,
    ],
    define: {
      __DEMO__: JSON.stringify(demo),
      __BUILD_ID__: JSON.stringify("web-v3"),
      __LOCALE_FILES__: JSON.stringify(localeFiles),
    },
    build: {
      outDir: demo ? "dist-demo" : "dist",
      target: ["chrome120", "firefox120", "safari17.4"],
      assetsInlineLimit: 0,
      cssCodeSplit: false,
      sourcemap: false,
      minify: true,
      modulePreload: false,
      rolldownOptions: {
        output: {
          entryFileNames: "app.[hash].js",
          chunkFileNames: "chunk-[hash].js",
          // Flat files beside the entry so the controller serves one level.
          assetFileNames: (asset) => {
            const name = asset.names[0] ?? "";
            if (name.endsWith(".css")) return "app.[hash][extname]";
            if (name.endsWith(".woff2")) return "font-[hash][extname]";
            return "[name].[hash][extname]";
          },
          // Notices once, in the entry; chunks carry no duplicate.
          banner: (chunk) => (chunk.isEntry ? notices : ""),
        },
      },
    },
    server: {
      host: "127.0.0.1",
      strictPort: true,
      // The hand-converted brand SVGs live at the repository root.
      fs: { allow: [base, resolve(base, "../../assets/brand")] },
    },
    preview: {
      host: "127.0.0.1",
      strictPort: true,
      headers: {
        "Content-Security-Policy": headerCsp,
        "X-Content-Type-Options": "nosniff",
        "Referrer-Policy": "no-referrer",
        "X-Frame-Options": "DENY",
        "Permissions-Policy":
          "camera=(), microphone=(), geolocation=(), payment=(), usb=()",
        "X-Robots-Tag": "noindex, nofollow",
        "Cache-Control": "no-cache",
        "X-Rolvya-Static": "public-shell-v1",
      },
    },
  };
});
