import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";
afterEach(cleanup);

// jsdom lacks the layout APIs React Flow measures with; inert stand-ins let
// the graph mount so its accessible structure can be tested.
class ResizeObserverStub {
  observe() {}
  unobserve() {}
  disconnect() {}
}
globalThis.ResizeObserver ??=
  ResizeObserverStub as unknown as typeof ResizeObserver;
if (!("DOMMatrixReadOnly" in globalThis))
  Object.assign(globalThis, {
    DOMMatrixReadOnly: class {
      m22 = 1;
      constructor() {}
    },
  });
if (!window.matchMedia)
  Object.assign(window, {
    matchMedia: (query: string) => ({
      matches: false,
      media: query,
      addEventListener() {},
      removeEventListener() {},
    }),
  });
// jsdom lacks scrolling APIs that cmdk and the sections call.
Element.prototype.scrollIntoView ??= function scrollIntoView() {};
Element.prototype.scrollTo ??= function scrollTo() {};
