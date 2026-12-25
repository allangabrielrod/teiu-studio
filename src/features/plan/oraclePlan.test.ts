import { describe, expect, it } from "vitest";
import { parseOraclePlan, type OracleExplain, type OracleStep } from "./oraclePlan";

const step = (values: Partial<OracleStep>): OracleStep => ({
  depth: 0, operation: "SELECT STATEMENT", options: null, owner: null, object: null, access: null, filter: null,
  rows: null, elapsedUs: null, actualRows: null, starts: null, tableRows: null, ...values,
});
const scan = step({ depth: 1, operation: "TABLE ACCESS", options: "FULL", owner: "SHOP", object: "ORDERS", filter: '"CUSTOMER_ID"=42', starts: 1, actualRows: 10, tableRows: 5000, elapsedUs: 3000 });
const measured = (...steps: OracleStep[]): OracleExplain => ({ oracle: { estimated: null, steps } });

describe("parseOraclePlan", () => {
  it("counts for a step only the time the steps under it did not take", () => {
    // Act
    const plan = parseOraclePlan(measured(step({ elapsedUs: 5000 }), scan));

    // Assert
    expect(plan.steps.map((s) => s.ms)).toEqual([2, 3]);
  });

  it("shows the rows expected of a plan that was not measured", () => {
    // Act
    const plan = parseOraclePlan({ oracle: { estimated: "write", steps: [step({ rows: 7 })] } });

    // Assert
    expect(plan.steps[0].rows).toBe("about 7 rows");
  });

  it("suggests an index for a measured full scan that discards most of the table", () => {
    // Act
    const plan = parseOraclePlan(measured(scan));

    // Assert
    expect(plan.steps[0].suggestion).toBe('CREATE INDEX "IDX_ORDERS_CUSTOMER_ID" ON "SHOP"."ORDERS" ("CUSTOMER_ID");');
  });

  it("suggests no index for a filter it does not fully understand", () => {
    // Act
    const plan = parseOraclePlan(measured({ ...scan, filter: 'UPPER("NAME")=\'A\'' }));

    // Assert
    expect(plan.steps[0].suggestion).toBeNull();
  });
});
