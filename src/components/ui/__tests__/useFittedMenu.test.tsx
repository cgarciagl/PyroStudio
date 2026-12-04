// @vitest-environment jsdom
import { describe, it, expect } from "vitest";
import React, { act, useRef } from "react";
import { createRoot } from "react-dom/client";
import { useFittedMenu } from "../useFittedMenu";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function render(contentHeight: number, opts?: { canUseColumns?: boolean }) {
  let columns = false;
  const Menu = () => {
    const ref = useRef<HTMLDivElement>(null);
    columns = useFittedMenu(ref, 50, 700, opts).twoColumns;
    return React.createElement("div", {
      ref: (el: HTMLDivElement | null) => {
        (ref as React.MutableRefObject<HTMLDivElement | null>).current = el;
        if (el) {
          Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => (columns ? contentHeight / 2 : contentHeight) });
          el.getBoundingClientRect = () => ({ width: 200, height: columns ? contentHeight / 2 : contentHeight } as DOMRect);
        }
      },
      style: { visibility: "hidden" },
    });
  };
  const host = document.createElement("div");
  act(() => createRoot(host).render(React.createElement(Menu)));
  return { columns, el: host.firstElementChild as HTMLElement };
}

describe("useFittedMenu", () => {
  it("switches to two columns when one column does not fit the window", () => {
    Object.assign(window, { innerWidth: 1280, innerHeight: 600 });
    const { columns, el } = render(900);
    expect(columns).toBe(true);
    expect(el.style.visibility).toBe("visible");
    // 450 px tall opened at y=700 on a 600 px window: placed inside it.
    expect(parseInt(el.style.top, 10)).toBeLessThanOrEqual(600 - 450 - 10);
  });

  it("keeps one column when it fits or columns are not allowed", () => {
    Object.assign(window, { innerWidth: 1280, innerHeight: 800 });
    expect(render(300).columns).toBe(false);
    expect(render(900, { canUseColumns: false }).columns).toBe(false);
  });

  it("keeps one column on narrow windows", () => {
    Object.assign(window, { innerWidth: 400, innerHeight: 600 });
    expect(render(900).columns).toBe(false);
  });
});
