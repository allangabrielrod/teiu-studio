import type { DumpOptions, DumpSelection, DumpTable } from "../../ipc";

/** What was unchecked or checked by hand, by `tableKey`. */
export type Choices = Record<string, Partial<Pick<DumpSelection, "structure" | "data">>>;

export const tableKey = ({ schema, name }: { schema: string; name: string }) => JSON.stringify([schema, name]);

/** Every table with its two boxes: all checked, unless one table was picked alone. */
export function selection(tables: DumpTable[], choices: Choices, only: { schema: string; name: string } | null): DumpSelection[] {
  return tables.map((table) => {
    const picked = !only || tableKey(only) === tableKey(table);
    const { structure = picked, data = picked } = choices[tableKey(table)] ?? {};
    return { schema: table.schema, name: table.name, structure, data };
  });
}

export const initialOptions: DumpOptions = {
  format: "insert",
  rowsPerInsert: 100,
  drop: true,
  createDatabase: false,
  owners: false,
  gzip: false,
};

/** What the Quick method writes: nothing but the tables and their rows. */
export const quickOptions: DumpOptions = { ...initialOptions, drop: false };

export function dumpFileName(database: string, gzip: boolean, now = new Date()) {
  const two = (n: number) => String(n).padStart(2, "0");
  const day = `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
  return `${database}_${day}.sql${gzip ? ".gz" : ""}`;
}
