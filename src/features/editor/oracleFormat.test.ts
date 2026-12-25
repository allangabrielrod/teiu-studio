import { describe, expect, it } from "vitest";
import { formatSql } from "./format";

const format = (script: string) => formatSql(script, { engine: "oracle" });

describe("formatSql for Oracle", () => {
  it("lays out a query with uppercase keywords", () => {
    // Act
    const result = format("select id,name from customers where id=1");

    // Assert
    expect(result).toBe("SELECT\n  id,\n  name\nFROM\n  customers\nWHERE\n  id = 1");
  });

  it.each([
    ["alternative quoted string", "select q'[it's  from]' from dual", "q'[it's  from]'"],
    ["national alternative quoted string", "select nq'{a;  b}' from dual", "nq'{a;  b}'"],
    ["hint", "select /*+ index(o  orders_status) */ id from orders o", "/*+ index(o  orders_status) */"],
    ["line hint", "select --+ full(o)\n id from orders o", "--+ full(o)\n"],
    ["quoted name", 'select "Select  From" from t', '"Select  From"'],
    ["field of a JSON document", "select t.doc.Order.date from t", "t.doc.Order.date"],
    ["database link", "select * from t@remote", "t@remote"],
    ["bind variable", "select * from t where id = :Id", ":Id"],
  ])("leaves a %s intact", (_name, script, kept) => {
    // Act
    const result = format(script);

    // Assert
    expect(result).toContain(kept);
  });

  it("formats a column named like a kind of PL/SQL", () => {
    // Act
    const result = format("create table t (type varchar2(1))");

    // Assert
    expect(result).not.toBeNull();
  });

  it("keeps the line that ends a statement", () => {
    // Act
    const result = format("select 1 from dual\n/\nselect 2 from dual");

    // Assert
    expect(result).toContain("\n/\n");
  });

  it.each([
    ["PL/SQL block", "begin\n  null;\nend;\n/"],
    ["procedure", "create or replace procedure p as begin null; end;\n/"],
    ["anonymous block with declarations", "declare n number; begin n := 1; end;"],
    ["function inside a query", "with function f return number is begin return 1; end; select f from dual"],
    ["SQL*Plus command", "set define off\nselect 1 from dual;"],
    ["substitution variable", "select &col from dual"],
    ["unclosed alternative quoted string", "select q'[abc from dual"],
    ["unclosed comment", "select 1 /* from dual"],
    ["binary double the layout would split", "select 1.5d from dual"],
  ])("does not change a %s", (_name, script) => {
    // Act
    const result = format(script);

    // Assert
    expect(result === null || result === script).toBe(true);
  });
});
