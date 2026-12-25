// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { visible } from "../approval/visible";
import { Code } from "./Code";

vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

let host: HTMLElement;
let root: Root;

const render = (node: ReactNode) => act(async () => root.render(<pre>{node}</pre>));
const texts = (selector: string) => [...host.querySelectorAll(selector)].map((n) => n.textContent);

const sql = "-- note\r\nDELETE FROM \"a b\" /* why */ WHERE id = 1 AND name = 'x\u202Ey' 😀\r\n\t;\r";

describe("read-only highlighted code", () => {
  beforeEach(() => {
    host = document.body.appendChild(document.createElement("div"));
    root = createRoot(host);
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it.each(["postgres", "mysql", "sqlserver", "oracle", "cassandra", "redis", "mongodb", "json"] as const)("keeps every character of the text with the %s grammar", async (engine) => {
    // Act
    await render(<Code code={sql} engine={engine} />);

    // Assert
    expect(host.textContent).toBe(sql);
  });

  it("colors keywords and strings", async () => {
    // Act
    await render(<Code code="SELECT 'a'" />);

    // Assert
    expect([texts(".k"), texts(".s")]).toEqual([["SELECT"], ["'a'"]]);
  });

  it("dims comments", async () => {
    // Act
    await render(<Code code="SELECT 1 -- why" />);

    // Assert
    expect(texts(".code-comment")).toEqual(["-- why"]);
  });

  it("does not dim anything that is about to be approved", async () => {
    // Act
    await render(<Code code="/*!50000 DROP TABLE t */" engine="mysql" guarded />);

    // Assert
    expect(texts(".code-comment")).toEqual([]);
  });

  it("writes hidden characters the same way as without highlighting", async () => {
    // Arrange
    await render(visible(sql));
    const plain = host.textContent;

    // Act
    await render(<Code code={sql} guarded show={visible} />);

    // Assert
    expect(host.textContent).toBe(plain);
  });

  it("tells the keys of JSON from its strings", async () => {
    // Act
    await render(<Code code={'{"a": "b"}'} engine="json" />);

    // Assert
    expect([texts(".tk"), texts(".ts")]).toEqual([['"a"'], ['"b"']]);
  });

  it("leaves the digits of a name uncolored", async () => {
    // Act
    await render(<Code code="db.orders2024.find({})" engine="mongodb" />);

    // Assert
    expect(texts(".tn")).toEqual([]);
  });

  it("leaves Redis commands plain", async () => {
    // Act
    await render(<Code code="SET key 'value'" engine="redis" />);

    // Assert
    expect(host.querySelector("span")).toBeNull();
  });
});
