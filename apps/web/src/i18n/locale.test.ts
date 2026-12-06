import { expect, it } from "vitest";
import { en } from "./en";
import tr from "./catalogs/tr.json";
import { formatMoney, loadCatalog, parseCatalog } from "./locale";

it("formats exact large minor units and currency exponents", () => {
  expect(formatMoney("900719925474099199", "USD", "en")).toBe(
    "$9,007,199,254,740,991.99",
  );
  expect(formatMoney("123", "JPY", "en")).toBe("¥123");
  expect(formatMoney("1234", "KWD", "en")).toContain("1.234");
  expect(formatMoney("-1", "USD", "en")).toContain("0.01");
  expect(formatMoney(null, "USD", "en")).toBe("—");
  expect(formatMoney("1.1", "USD", "en")).toBe("—");
});

it("a downloaded catalog keeps only known string keys and falls back to English", () => {
  const out = parseCatalog({
    "nav.projects": "Projeler",
    "not.a.key": "x",
    "nav.costs": 3,
  });
  expect(out["nav.projects"]).toBe("Projeler");
  expect(out["nav.costs"]).toBe(en["nav.costs"]);
  expect("not.a.key" in out).toBe(false);
  expect(() => parseCatalog([])).toThrow();
});

it("pseudolocalized labels are longer and never invent new keys", async () => {
  const pseudo = await loadCatalog("qps-ploc");
  expect(pseudo["nav.results"].length).toBeGreaterThan(
    en["nav.results"].length,
  );
  expect(Object.keys(pseudo).sort()).toEqual(Object.keys(en).sort());
});

it("every shipped catalog translates exactly the English keys with the same placeholders", () => {
  const catalogs = import.meta.glob<Record<string, string>>(
    "./catalogs/*.json",
    {
      eager: true,
      import: "default",
    },
  );
  const names = (s: string) =>
    [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
  for (const [file, catalog] of Object.entries(catalogs)) {
    expect(Object.keys(catalog).sort(), file).toEqual(Object.keys(en).sort());
    for (const [key, text] of Object.entries(catalog))
      expect(names(text), `${file} ${key}`).toEqual(
        names(en[key as keyof typeof en]),
      );
  }
  expect(tr["nav.projects"]).not.toBe(en["nav.projects"]);
});
