// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Profile } from "../../ipc";

const treeChildren = vi.fn(async () => [{ label: "admin" }, { label: "shop" }]);
const profilingLevel = vi.fn(async () => 0);
const setProfilingLevel = vi.fn(async () => {});
const documentStatistics = vi.fn(async () => ({ status: "profilerOff" }));
vi.mock("../../ipc", () => ({ api: { treeChildren, profilingLevel, setProfilingLevel, documentStatistics }, toDbError: (e: unknown) => e }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });
vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);

const { useApp } = await import("../../app/store");
const { DocumentProfiler } = await import("./DocumentProfiler");

const profile: Profile = { id: "m", name: "catalog", engine: "mongodb", host: "localhost", port: 27017, database: "admin", user: "", ssl: "off", environment: "development", readOnly: false };

let root: Root;
const mount = async (change: Partial<Profile> = {}) => {
  useApp.setState({ connections: [{ ...profile, ...change }], activeId: "m", connected: { m: true }, writable: {} });
  root = createRoot(document.body.appendChild(document.createElement("div")));
  await act(async () => root.render(<DocumentProfiler id="m" />));
};
const button = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === label)!;

beforeEach(() => vi.clearAllMocks());
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
});

describe("MongoDB profiler", () => {
  it("changes no level before it is confirmed", async () => {
    // Arrange
    await mount();

    // Act
    await act(async () => button("Profile all operations").click());

    // Assert
    expect(setProfilingLevel).not.toHaveBeenCalled();
  });

  it("offers no level on production before writing is enabled", async () => {
    // Act
    await mount({ environment: "production" });

    // Assert
    expect(button("Profile all operations").disabled).toBe(true);
  });
});
