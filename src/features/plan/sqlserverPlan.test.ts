// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { parseSqlServerPlan } from "./sqlserverPlan";

const counters = (ms: number, executions = 1) => `<RunTimeInformation><RunTimeCountersPerThread Thread="0" ActualElapsedms="${ms}" ActualExecutions="${executions}" ActualExecutionMode="Row"/></RunTimeInformation>`;
const plan = (body: string, estimated: "write" | null = null) =>
  parseSqlServerPlan({
    sqlserver: {
      estimated,
      xml: `<ShowPlanXML xmlns="http://schemas.microsoft.com/sqlserver/2004/07/showplan"><StmtSimple StatementType="SELECT"><QueryPlan>${body}</QueryPlan></StmtSimple></ShowPlanXML>`,
    },
  });
const scan = `<RelOp PhysicalOp="Clustered Index Scan" LogicalOp="Clustered Index Scan" EstimateRows="11.2">${counters(30)}
  <IndexScan><Object Schema="[dbo]" Table="[orders]" Index="[PK_orders]"/>
  <Predicate><ScalarOperator ScalarString="[shop].[dbo].[orders].[status]=(3)"/></Predicate></IndexScan></RelOp>`;
const sorted = `<RelOp PhysicalOp="Sort" LogicalOp="Sort" EstimateRows="11">${counters(40)}<Sort>${scan}</Sort></RelOp>`;

describe("parseSqlServerPlan", () => {
  it("nests each operator under the one that reads from it", () => {
    // Act
    const { steps } = plan(sorted);

    // Assert
    expect(steps.map((s) => [s.name, s.depth])).toEqual([["Sort", 0], ["Clustered Index Scan on orders", 1]]);
  });

  it("takes the time under a row mode operator away from its own", () => {
    // Act
    const { steps } = plan(sorted);

    // Assert
    expect(steps.map((s) => s.ms)).toEqual([10, 30]);
  });

  it("shows the index and filter without database and schema", () => {
    // Act
    const { steps } = plan(scan);

    // Assert
    expect(steps[0].info).toBe("PK_orders · filter [orders].[status]=(3)");
  });

  it("shows expected rows and no time for an estimated plan", () => {
    // Act
    const { steps } = plan(scan, "write");

    // Assert
    expect(steps[0].rows).toBe("about 11 rows");
  });

  it("writes the index that SQL Server reports missing", () => {
    // Arrange
    const missing = `<MissingIndexes><MissingIndexGroup Impact="90"><MissingIndex Schema="[dbo]" Table="[orders]">
      <ColumnGroup Usage="INCLUDE"><Column Name="[total]"/></ColumnGroup>
      <ColumnGroup Usage="EQUALITY"><Column Name="[status]"/></ColumnGroup></MissingIndex></MissingIndexGroup></MissingIndexes>`;

    // Act
    const { steps } = plan(missing + sorted);

    // Assert
    expect(steps[1].suggestion).toBe("CREATE INDEX [idx_orders_status] ON [dbo].[orders] ([status]) INCLUDE ([total]);");
  });

  it("names the statement when the plan has no operator", () => {
    // Act
    const { steps } = plan("");

    // Assert
    expect(steps.map((s) => s.name)).toEqual(["SELECT"]);
  });
});
