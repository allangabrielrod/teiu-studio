import { describe, expect, it } from "vitest";
import { parseMysqlPlan, suggestMysqlIndex, type MysqlNode } from "./mysqlPlan";

const scan = (extra: Partial<MysqlNode> = {}): MysqlNode => ({
  operation: "Table scan on o",
  access_type: "table",
  alias: "o",
  table_name: "orders",
  schema_name: "shop",
  estimated_rows: 5000,
  actual_rows: 5000,
  actual_loops: 1,
  actual_last_row_ms: 4,
  ...extra,
});

const filter = (extra: Partial<MysqlNode> = {}): MysqlNode => ({
  operation: "Filter: (o.status = 'paid')",
  access_type: "filter",
  condition: "(o.status = 'paid')",
  actual_rows: 10,
  actual_loops: 1,
  actual_last_row_ms: 5,
  inputs: [scan()],
  ...extra,
});

const measured = (root: MysqlNode) => ({ mysql: { estimated: null, root } });

describe("parseMysqlPlan", () => {
  it("indents each step under its parent, subqueries included", () => {
    // Arrange
    const json = measured(filter({ inputs_from_select_list: [scan()] }));

    // Act
    const { steps } = parseMysqlPlan(json);

    // Assert
    expect(steps.map((s) => s.depth)).toEqual([0, 1, 1]);
  });

  it("gives each step its time without the steps under it", () => {
    // Arrange
    const json = measured(filter());

    // Act
    const { steps } = parseMysqlPlan(json);

    // Assert
    expect(steps.map((s) => s.ms)).toEqual([1, 4]);
  });

  it("separates the name of an operation from its details", () => {
    // Arrange
    const json = measured(scan({ operation: "Index lookup on o using status (status='paid')" }));

    // Act
    const [step] = parseMysqlPlan(json).steps;

    // Assert
    expect([step.name, step.info]).toEqual(["Index lookup on o using status", "status='paid'"]);
  });

  it("says that a step never ran", () => {
    // Arrange
    const json = measured(scan({ actual_loops: null, actual_rows: null, actual_last_row_ms: null }));

    // Act
    const [step] = parseMysqlPlan(json).steps;

    // Assert
    expect(step.note).toBe("This step never ran.");
  });

  it("gives an estimated step its expected rows", () => {
    // Arrange
    const json = { mysql: { estimated: "write" as const, root: scan() } };

    // Act
    const [step] = parseMysqlPlan(json).steps;

    // Assert
    expect(step.rows).toBe("about 5000 rows");
  });
});

describe("suggestMysqlIndex", () => {
  it("suggests an index for a scan that discards most rows", () => {
    // Arrange
    const node = filter();

    // Act
    const sql = suggestMysqlIndex(node);

    // Assert
    expect(sql).toBe("CREATE INDEX `idx_orders_status` ON `shop`.`orders` (`status`);");
  });

  it("suggests nothing when most rows are kept", () => {
    // Arrange
    const node = filter({ actual_rows: 4000 });

    // Act
    const sql = suggestMysqlIndex(node);

    // Assert
    expect(sql).toBeNull();
  });

  it("suggests nothing for a filter it does not fully understand", () => {
    // Arrange
    const node = filter({ condition: "((o.status = 'paid') or (o.id = 1))" });

    // Act
    const sql = suggestMysqlIndex(node);

    // Assert
    expect(sql).toBeNull();
  });
});
