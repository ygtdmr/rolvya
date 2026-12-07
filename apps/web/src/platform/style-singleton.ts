/**
 * Stand-in for `react-style-singleton`, aliased in vite.config.ts. Radix's
 * modal scroll lock (react-remove-scroll-bar) injects a <style> element at
 * runtime, which the strict `style-src 'self'` policy refuses and reports.
 * The same rules live in tokens.css under `body[data-scroll-locked]`, keyed
 * by the attribute the library still sets, so nothing is injected here.
 */
export const stylesheetSingleton = () => ({ add() {}, remove() {} });
export const styleHookSingleton = () => () => {};
export const styleSingleton = () => () => null;
