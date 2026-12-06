/// <reference types="vite/client" />
declare const __DEMO__: boolean;
declare const __BUILD_ID__: string;
declare const __LOCALE_FILES__: Partial<
  Record<"tr" | "de" | "es" | "ja", string>
>;
declare module "virtual:rolvya-styles" {
  const css: string;
  export default css;
}
