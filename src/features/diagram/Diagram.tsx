import { useEffect, useMemo, useRef, useState } from "react";
import { useApp, useT } from "../../app/store";
import { api, toDbError, type DbError, type SchemaDiagram } from "../../ipc";
import { walker } from "../../theme";
import { arrange, boxes, detail, extent, routes, type Positions } from "./layout";
import { themeColors, toPng } from "./png";
import { Art } from "../../theme/Art";
import { errorMessage } from "../../app/errors";
import { engineOf } from "../../app/engines";

const ZOOMS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 2];

function useDiagram(connectionId: string, database: string, schema: string) {
  /** Changes on Refresh and after a column is added. */
  const version = useApp((s) => s.treeVersion[connectionId] ?? 0);
  const [diagram, setDiagram] = useState<SchemaDiagram | null>(null);
  const [error, setError] = useState<DbError | null>(null);
  useEffect(() => {
    let stale = false;
    setDiagram(null);
    setError(null);
    api.schemaDiagram(connectionId, database, schema).then(
      (loaded) => !stale && setDiagram(loaded),
      (failure) => !stale && setError(toDbError(failure)),
    );
    return () => void (stale = true);
  }, [connectionId, database, schema, version]);
  return { diagram, error };
}

interface Props {
  connectionId: string;
  database: string;
  schema: string;
  /** What the bar starts with. */
  lead: React.ReactNode;
  /** The table to point out, when the diagram is a view of one. */
  current?: string;
}

/** The boxes of one schema, with the bar that arranges and exports them. */
export function Diagram({ connectionId, database, schema, lead, current }: Props) {
  const t = useT();
  const theme = useApp((s) => s.theme);
  /** MySQL and Cassandra have nothing below a database: `schema` is then the database itself. */
  const schemaless = useApp((s) => ["mysql", "cassandra"].includes(engineOf(s.connections.find((c) => c.id === connectionId)).id));
  const names = schemaless ? [database] : [database, schema];
  const { diagram, error } = useDiagram(connectionId, database, schema);
  /** Where boxes were dragged to; the others stay where they are arranged. */
  const [moved, setMoved] = useState<Positions>({});
  const [zoom, setZoom] = useState(1);
  const [saving, setSaving] = useState(false);
  const canvas = useRef<HTMLDivElement>(null);
  const drag = useRef<{ name: string; x: number; y: number; from: { x: number; y: number } } | null>(null);

  useEffect(() => setMoved({}), [diagram]);
  const arranged = useMemo(() => (diagram ? arrange(diagram.tables, diagram.relations) : {}), [diagram]);
  const placed = diagram ? boxes(diagram.tables, { ...arranged, ...moved }) : [];
  const lines = diagram ? routes(placed, diagram.relations) : [];
  const size = extent(placed, lines);
  const step = ZOOMS.indexOf(zoom);

  const exportPng = async () => {
    setSaving(true);
    const { notify } = useApp.getState();
    try {
      const png = await toPng(placed, lines, themeColors(canvas.current!));
      const path = await api.exportDiagram(names.join("-"), png);
      if (path) notify("Diagram saved to {0}", path);
    } catch (failure) {
      useApp.getState().notifyError(failure);
    } finally {
      setSaving(false);
    }
  };

  const description = diagram
    ? [
        t("Entity diagram of {0}: {1} tables", names.join(" · "), diagram.tables.length),
        ...diagram.relations.map((r) => t("{0} references {1}", `${r.table} (${r.columns.join(", ")})`, `${r.target} (${r.targetColumns.join(", ")})`)),
      ].join(". ")
    : "";

  return (
    <>
      <div className="bar wrap">
        {lead}
        <span className="sp er-zoom">
          <button className="btn" aria-label={t("Zoom out")} title={t("Zoom out")} disabled={step === 0} onClick={() => setZoom(ZOOMS[step - 1])}>−</button>
          <span className="mu">{Math.round(zoom * 100)}%</span>
          <button className="btn" aria-label={t("Zoom in")} title={t("Zoom in")} disabled={step === ZOOMS.length - 1} onClick={() => setZoom(ZOOMS[step + 1])}>+</button>
        </span>
        <button className="btn" disabled={!diagram} onClick={() => setMoved({})}>{t("Auto arrange")}</button>
        <button className="btn" disabled={!placed.length || saving} onClick={() => void exportPng()}>{t("Export PNG")}</button>
      </div>
      {error && (
        <div className="note-line">
          <div className="err" role="alert">
            <span className="mono">{errorMessage(t, error)}</span>
            {error.hint && <div>{t(error.hint)}</div>}
          </div>
        </div>
      )}
      {!diagram ? (
        <div className="state" role="status">
          {!error && <Art className="wait" svg={walker(theme)} height={56} />}
        </div>
      ) : !placed.length ? (
        <div className="state"><span className="mu">{t(schemaless ? "No tables in this database" : "No tables in this schema")}</span></div>
      ) : (
        <div className="er" ref={canvas}>
          {/* The picture is described as a whole; the list below holds the columns. */}
          <div role="img" aria-label={description} style={{ width: size.width * zoom, height: size.height * zoom, overflow: "hidden" }}>
            <div style={{ position: "relative", width: size.width, height: size.height, transform: `scale(${zoom})`, transformOrigin: "0 0" }}>
              <svg className="er-lines" width={size.width} height={size.height}>
                {lines.map((line, index) => <path key={index} d={`M${line.map((p) => `${p.x} ${p.y}`).join("L")}`} />)}
              </svg>
              {placed.map(({ table, x, y, width }) => (
                <div
                  key={table.name}
                  className={`er-box mono ${table.name === current ? "on" : ""}`}
                  style={{ left: x, top: y, width }}
                  onPointerDown={(e) => {
                    if (e.button !== 0) return;
                    e.currentTarget.setPointerCapture(e.pointerId);
                    drag.current = { name: table.name, x: e.clientX, y: e.clientY, from: { x, y } };
                  }}
                  onPointerMove={(e) => {
                    const held = drag.current;
                    if (held?.name !== table.name) return;
                    const to = {
                      x: Math.max(0, held.from.x + (e.clientX - held.x) / zoom),
                      y: Math.max(0, held.from.y + (e.clientY - held.y) / zoom),
                    };
                    setMoved((all) => ({ ...all, [table.name]: to }));
                  }}
                  onPointerUp={() => (drag.current = null)}
                  onPointerCancel={() => (drag.current = null)}
                >
                  <div className="er-name">{table.name}</div>
                  {table.columns.map((column) => (
                    <div key={column.name} className="er-column">
                      <span>{column.name}</span>
                      <span className="mu">{detail(column)}</span>
                    </div>
                  ))}
                </div>
              ))}
            </div>
          </div>
          <ul className="sr-only">
            {diagram.tables.map((table) => (
              <li key={table.name}>
                {table.name}: {table.columns.map((c) => [c.name, c.dataType, c.primary && t("primary key"), c.foreign && t("foreign key")].filter(Boolean).join(" ")).join(", ")}
              </li>
            ))}
          </ul>
        </div>
      )}
    </>
  );
}
