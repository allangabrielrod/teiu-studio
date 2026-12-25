// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useApp } from "../../app/store";
import { api } from "../../ipc";
import { CqlKeys } from "./CqlKeys";

vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

let root: Root;
let host: HTMLDivElement;

beforeEach(() => {
  vi.useFakeTimers();
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  useApp.setState({ connected: { c: true }, tabs: [{ id: 1, label: "query_1.sql", sql: "SELECT * FROM page_views" }], tabId: 1 });
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const render = () => act(async () => {
  root.render(<CqlKeys connectionId="c" />);
});

describe("CqlKeys", () => {
  it("shows the partition and clustering keys of the table in the editor", async () => {
    // Arrange
    vi.spyOn(api, "tableKeys").mockResolvedValue({ partition: ["day"], clustering: [{ name: "viewed_at", descending: true }] });
    await render();

    // Act
    await act(() => vi.advanceTimersByTimeAsync(300));

    // Assert
    expect(host.textContent).toBe("Partition key: dayClustering: viewed_at desc");
  });

  it("shows nothing when the editor names no table", async () => {
    // Arrange
    vi.spyOn(api, "tableKeys").mockResolvedValue(null);
    await render();

    // Act
    await act(() => vi.advanceTimersByTimeAsync(300));

    // Assert
    expect(host.textContent).toBe("");
  });
});
