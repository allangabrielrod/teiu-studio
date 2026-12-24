// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { loadArt, mascot, walker } from ".";
import { Art } from "./Art";

vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

let host: HTMLElement;
let root: Root;
const render = (svg: string) => act(async () => root.render(<Art svg={svg} height={56} />));

describe("mascot art", () => {
  beforeAll(() => loadArt("teiu"));
  beforeEach(() => {
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("draws the blinking mascot inside the page, with its animation", async () => {
    // Act
    await render(mascot("teiu"));

    // Assert
    expect(host.querySelector("svg animate")).not.toBeNull();
  });

  it("draws the walking mascot inside the page, with its animation", async () => {
    // Act
    await render(walker("teiu"));

    // Assert
    expect(host.querySelector("svg animate")).not.toBeNull();
  });

  it("does not load the mascot as an image", async () => {
    // Act
    await render(mascot("teiu"));

    // Assert
    expect(host.querySelector("img")).toBeNull();
  });
});
