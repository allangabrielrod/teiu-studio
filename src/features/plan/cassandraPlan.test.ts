import { describe, expect, it } from "vitest";
import { parseCassandraTrace, type CassandraTrace } from "./cassandraPlan";

const event = (elapsedUs: number, source = "10.0.0.1", activity = "Parsing SELECT") => ({ activity, source, thread: "t", elapsedUs });

const trace = (events: CassandraTrace["cassandraTrace"]["events"], durationUs: number | null = 1000): CassandraTrace => ({
  cassandraTrace: { durationUs, coordinator: "10.0.0.1", rows: 0, events },
});

describe("parseCassandraTrace", () => {
  it("gives a step the time since the event before it on the same node", () => {
    // Act
    const plan = parseCassandraTrace(trace([event(100), event(50, "10.0.0.2"), event(400)]));

    // Assert
    expect(plan.steps.map((s) => s.ms)).toEqual([0.1, 0.05, 0.3]);
  });

  it("indents what other nodes than the coordinator did", () => {
    // Act
    const plan = parseCassandraTrace(trace([event(100), event(50, "10.0.0.2")]));

    // Assert
    expect(plan.steps.map((s) => s.depth)).toEqual([0, 1]);
  });

  it("takes the latest event as the total while the server has not written it", () => {
    // Act
    const plan = parseCassandraTrace(trace([event(100), event(700)], null));

    // Assert
    expect(plan.totalMs).toBe(0.7);
  });

  it("explains a read that skipped tombstones", () => {
    // Act
    const plan = parseCassandraTrace(trace([event(10, "10.0.0.1", "Read 1 live rows and 40 tombstone cells")]));

    // Assert
    expect(plan.steps[0].note).toBe("Tombstones mark deleted data, which a read still has to skip.");
  });
});
