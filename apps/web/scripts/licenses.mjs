import { readFileSync, existsSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
export function licenseBanner(root = process.cwd()) {
  const lock = JSON.parse(
    readFileSync(resolve(root, "package-lock.json"), "utf8"),
  );
  const sections = [];
  const inventory = [];
  for (const [path, record] of Object.entries(lock.packages)) {
    if (!path || record.dev || record.devOptional) continue;
    // Bundled dependencies inherit the dev status of the package that ships them.
    const owners = [...path.matchAll(/\/node_modules\//g)].map((m) =>
      path.slice(0, m.index),
    );
    if (
      owners.some((o) => lock.packages[o]?.dev || lock.packages[o]?.devOptional)
    )
      continue;
    const directory = resolve(root, path);
    if (!existsSync(directory)) {
      if (record.optional) continue;
      throw Error(`Missing runtime dependency ${path}`);
    }
    const pkg = JSON.parse(
      readFileSync(resolve(directory, "package.json"), "utf8"),
    );
    // Each reviewed license alone, or a conjunction of reviewed licenses
    // (e.g. "MIT and ISC" for a package that vendors ISC code).
    const reviewed =
      /^(MIT|ISC|BSD-2-Clause|BSD-3-Clause|Apache-2\.0|OFL-1\.1|Unlicense|0BSD|\(MIT OR Apache-2\.0\))$/;
    if (
      !(pkg.license ?? "")
        .split(/ and | AND /)
        .every((part) => reviewed.test(part.trim()))
    )
      throw Error(`Unreviewed runtime license: ${pkg.name}: ${pkg.license}`);
    const file = [
      "LICENSE",
      "LICENSE.md",
      "LICENSE.txt",
      "license",
      "license.txt",
    ].find((p) => existsSync(resolve(directory, p)));
    // A package without a license file needs a reviewed in-repo notice.
    const reviewedNotice = resolve(
      root,
      `scripts/vendor/notices/${pkg.name.replaceAll("/", "__")}.LICENSE`,
    );
    const notice = file
      ? resolve(directory, file)
      : existsSync(reviewedNotice)
        ? reviewedNotice
        : null;
    if (!notice) throw Error(`Missing license notice: ${pkg.name}`);
    inventory.push({
      name: pkg.name,
      version: pkg.version,
      license: pkg.license,
    });
    sections.push(
      `${pkg.name} ${pkg.version}\n${readFileSync(notice, "utf8")}`,
    );
  }
  const own = readFileSync(resolve(root, "../../LICENSE"), "utf8");
  return {
    inventory,
    banner:
      `/*! Rolvya and runtime third-party notices\n${own}\n${sections.join("\n\n")}\nBundled fonts: Inter and IBM Plex Mono (SIL OFL 1.1); icons: Lucide (ISC, derived Feather MIT). See apps/web/THIRD_PARTY_NOTICES.md in the source.\n*/`
        .replaceAll("*/", "* /")
        .replace(/\* \/$/, "*/"),
  };
}
if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href)
  console.log(JSON.stringify(licenseBanner().inventory, null, 2));
