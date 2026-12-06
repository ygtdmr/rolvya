import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { transform } from "lightningcss";
import { readFileSync, readdirSync, mkdirSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { resolve } from "node:path";
// @ts-expect-error Build-only JS module has a checked runtime contract.
import { licenseBanner } from "./scripts/licenses.mjs";
// @ts-expect-error Build-only JS module has adversarial path tests.
import { renderedPackages } from "./scripts/build-modules.mjs";
const hash = (value: string, algorithm = "sha256") =>
  createHash(algorithm).update(value).digest("base64");
export default defineConfig(({ mode, command }) => {
  const demo = mode === "demo";
  const base = process.cwd();
  const sources = [
    "node_modules/@xyflow/react/dist/style.css",
    "src/styles/app.css",
  ];
  const css =
    "/*rv-style-v1*/" +
    transform({
      filename: "rolvya.css",
      code: Buffer.from(
        sources
          .map((file) =>
            file.includes("@xyflow")
              ? "@layer vendor {" +
                readFileSync(resolve(base, file), "utf8") +
                "}"
              : readFileSync(resolve(base, file), "utf8"),
          )
          .join("\n"),
      ),
      minify: true,
      targets: {
        chrome: 120 << 16,
        firefox: 120 << 16,
        safari: (17 << 16) | (4 << 8),
      },
    }).code.toString();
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
  const csp = `default-src 'none'; script-src 'self'; style-src 'sha256-${hash(css)}'; style-src-attr 'none'; img-src 'self' https://cdn.jsdelivr.net; font-src https://cdn.jsdelivr.net; connect-src 'self'; worker-src 'self'; manifest-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'`;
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
    resolveId(id) {
      if (id === "virtual:rolvya-styles") return "\0" + id;
    },
    load(id) {
      if (id === "\0virtual:rolvya-styles")
        return `export default ${JSON.stringify(css)};`;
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
        const app = Object.values(bundle).filter((f) => f.type === "chunk");
        if (app.length !== 1 || !app[0])
          throw Error("Exactly one application chunk is required");
        const code = app[0].code,
          name = app[0].fileName;
        // Build-only provenance, outside the four-file deployment directory.
        // Track rendered modules rather than classifying every npm lock entry as shipped.
        const packages = renderedPackages(app[0].modules, base);
        mkdirSync(resolve(base, ".artifacts"), { recursive: true });
        writeFileSync(
          resolve(
            base,
            `.artifacts/bundle-${demo ? "demo" : "production"}.json`,
          ),
          JSON.stringify({
            version: 1,
            application: name,
            sha256: createHash("sha256").update(code).digest("hex"),
            packages,
          }) + "\n",
        );
        const html = bundle["index.html"];
        if (html?.type !== "asset")
          throw Error("Missing HTML asset: " + Object.keys(bundle).join(","));
        const integrity = `sha384-${hash(code, "sha384")}`;
        html.source = String(html.source).replace(
          /<script\b([^>]*?)src="([^"]+)"([^>]*)>/,
          `<script$1src="$2"$3 integrity="${integrity}">`,
        );
        const version = createHash("sha256")
          .update(code)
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
              "/" + name,
              "/manifest.webmanifest",
              // Hashed brand images and language catalogs, so the shell
              // renders offline in the chosen language.
              ...Object.keys(bundle)
                .filter((f) =>
                  /^(?:rolvya-[a-z-]+|locale-[a-z]{2})\.[\w-]{8,}\.(?:svg|json)$/.test(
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
    plugins: [react(), policy],
    define: {
      __DEMO__: JSON.stringify(demo),
      __BUILD_ID__: JSON.stringify("web-v2"),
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
          codeSplitting: false,
          entryFileNames: "app.[hash].js",
          // Brand SVGs stay separate external files (never inlined), flat
          // beside the app so the controller serves one directory level.
          assetFileNames: "[name].[hash][extname]",
          banner: licenseBanner(base).banner,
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
