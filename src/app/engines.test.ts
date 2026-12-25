import { describe, expect, it } from "vitest";
import type { Profile } from "../ipc";
import { engineOf, engines, switchEngine, worksWith } from "./engines";

const mysql = engines.find((e) => e.id === "mysql")!;
const redis = engines.find((e) => e.id === "redis")!;
const sqlServer = engines.find((e) => e.id === "sqlserver")!;
const profile: Profile = { id: "", name: "", host: "localhost", port: 5432, database: "postgres", user: "", ssl: "prefer", environment: "development", readOnly: false };

describe("engineOf", () => {
  it("reads a profile without an engine as PostgreSQL", () => {
    // Act
    const engine = engineOf(profile);

    // Assert
    expect(engine.id).toBe("postgres");
  });
});

describe("switchEngine", () => {
  it("moves a default port to the new engine's", () => {
    // Act
    const next = switchEngine(profile, "5432", mysql);

    // Assert
    expect(next.port).toBe("3306");
  });

  it("keeps a port the user typed", () => {
    // Act
    const next = switchEngine(profile, "6000", mysql);

    // Assert
    expect(next.port).toBe("6000");
  });

  it("keeps a database name the user typed", () => {
    // Act
    const next = switchEngine({ ...profile, database: "shop" }, "5432", mysql);

    // Assert
    expect(next.profile.database).toBe("shop");
  });

  it("turns encryption off when the new engine has no such mode", () => {
    // Act
    const next = switchEngine(profile, "5432", redis);

    // Assert
    expect(next.profile.ssl).toBe("off");
  });
});

describe("switchEngine to SQL Server", () => {
  it("starts with mandatory encryption that checks the certificate", () => {
    // Act
    const next = switchEngine(profile, "5432", sqlServer);

    // Assert
    expect(next.profile.ssl).toBe("require");
  });

  it("goes back to Prefer when leaving it", () => {
    // Act
    const next = switchEngine({ ...profile, engine: "sqlserver", ssl: "require" }, "1433", engines[0]);

    // Assert
    expect(next.profile.ssl).toBe("prefer");
  });
});

describe("worksWith", () => {
  it("lets MySQL use the planner", () => {
    // Act
    const works = worksWith(mysql, "plan");

    // Assert
    expect(works).toBe(true);
  });

  it("lets MySQL use the ER diagram", () => {
    // Act
    const works = worksWith(mysql, "diagram");

    // Assert
    expect(works).toBe(true);
  });

  it("lets MySQL use the table editor", () => {
    // Act
    const works = worksWith(mysql, "table");

    // Assert
    expect(works).toBe(true);
  });

  it("lets MySQL use the formatter", () => {
    // Act
    const works = worksWith(mysql, "format");

    // Assert
    expect(works).toBe(true);
  });

  it("lets MySQL use the profiler", () => {
    // Act
    const works = worksWith(mysql, "profiler");

    // Assert
    expect(works).toBe(true);
  });

  it("lets MySQL use backup and restore", () => {
    // Act
    const works = worksWith(mysql, "backup");

    // Assert
    expect(works).toBe(true);
  });

  it("lets MySQL use the history", () => {
    // Act
    const works = worksWith(mysql, "history");

    // Assert
    expect(works).toBe(true);
  });

  it("lets MySQL import files", () => {
    // Act
    const works = worksWith(mysql, "import");

    // Assert
    expect(works).toBe(true);
  });

  it("opens the planner for SQL Server", () => {
    // Act
    const works = worksWith(sqlServer, "plan");

    // Assert
    expect(works).toBe(true);
  });

  it("keeps backup closed for SQL Server", () => {
    // Act
    const works = worksWith(sqlServer, "backup");

    // Assert
    expect(works).toBe(false);
  });
});

describe("switchEngine to and from Cassandra", () => {
  const cassandra = engines.find((e) => e.id === "cassandra")!;

  it("starts in the datacenter datacenter1", () => {
    // Act
    const next = switchEngine(profile, "5432", cassandra);

    // Assert
    expect(next.profile.host).toBe("localhost/datacenter1");
  });

  it("drops the datacenter from the host when leaving it", () => {
    // Act
    const next = switchEngine({ ...profile, engine: "cassandra", host: "db1/dc2", ssl: "off" }, "9042", engines[0]);

    // Assert
    expect(next.profile.host).toBe("db1");
  });
});

describe("worksWith", () => {
  it("offers no import and export to an engine that stores documents", () => {
    // Arrange
    const mongo = engines.find((e) => e.id === "mongodb")!;

    // Act
    const works = worksWith(mongo, "transfer");

    // Assert
    expect(works).toBe(false);
  });
});

describe("worksWith for SQL Server", () => {
  it("lets it use the ER diagram", () => {
    // Act
    const works = worksWith(sqlServer, "diagram");

    // Assert
    expect(works).toBe(true);
  });

  it("lets it use the formatter", () => {
    // Act
    const works = worksWith(sqlServer, "format");

    // Assert
    expect(works).toBe(true);
  });
});
