import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ tableRows: vi.fn(), previewChanges: vi.fn(), applyChanges: vi.fn() }));
vi.mock("../../ipc", () => ({ api, toDbError: (e: unknown) => (typeof e === "object" ? e : { kind: "sql", message: String(e) }) }));

const { useTables, tableKey } = await import("./store");

const table = { connectionId: "a", database: "shop_dev", schema: "public", name: "orders" };
const state = () => useTables.getState().tables[tableKey(table)];

beforeEach(async () => {
  vi.resetAllMocks();
  api.tableRows.mockResolvedValue({ columns: [], primaryKey: ["id"], rows: [], clipped: [], truncated: false });
  api.previewChanges.mockResolvedValue(["INSERT"]);
  useTables.setState({ tables: {} });
  useTables.getState().addRow(table);
  await useTables.getState().openReview(table);
});

describe("apply", () => {
  it("sends the reviewed changes", async () => {
    // Act
    await useTables.getState().apply(table);

    // Assert
    expect(api.applyChanges).toHaveBeenCalledWith(
      "a",
      { database: "shop_dev", schema: "public", name: "orders" },
      [{ kind: "insert", values: [] }],
    );
  });

  it("clears the pending edits once applied", async () => {
    // Act
    await useTables.getState().apply(table);

    // Assert
    expect(state().added).toEqual([]);
  });

  it("keeps the pending edits when the server refuses them", async () => {
    // Arrange
    api.applyChanges.mockRejectedValue("denied");

    // Act
    await useTables.getState().apply(table);

    // Assert
    expect(state().added).toHaveLength(1);
  });

  it("does nothing without a review", async () => {
    // Arrange
    useTables.getState().closeReview(table);

    // Act
    await useTables.getState().apply(table);

    // Assert
    expect(api.applyChanges).not.toHaveBeenCalled();
  });
});

describe("review", () => {
  it("closes when the edits change", () => {
    // Act
    useTables.getState().addRow(table);

    // Assert
    expect(state().review).toBeNull();
  });
});

describe("forget", () => {
  it("drops the pending edits of the connection", () => {
    // Act
    useTables.getState().forget("a");

    // Assert
    expect(state()).toBeUndefined();
  });
});

describe("a failure after some changes went in", () => {
  it("keeps only the changes that were not applied", async () => {
    // Arrange
    useTables.getState().addRow(table);
    await useTables.getState().openReview(table);
    const left = state().added[1];
    api.applyChanges.mockImplementation(() => Promise.reject({ kind: "other", message: "no", partial: true, detailArgs: ["1", "2"] }));

    // Act
    await useTables.getState().apply(table);

    // Assert
    expect(state().added).toEqual([left]);
  });
});
