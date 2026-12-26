import type { EditorView } from "@codemirror/view";
import { useRef, useState } from "react";
import { Icon } from "../../app/icons";
import { modKey } from "../../app/platform";
import { engineOf, worksWith } from "../../app/engines";
import { useActive, useApp, useT } from "../../app/store";
import { ResultsPanel } from "../results/ResultsPanel";
import { CqlKeys } from "./CqlKeys";
import { KeyViews } from "../keys/KeyViews";
import { ObjectView } from "../objects/ObjectView";
import { useObjects } from "../objects/store";
import { openObject } from "../objects/actions";
import { formatEditor } from "./format";
import { NoFile } from "./NoFile";
import { SqlEditor, textToRun } from "./SqlEditor";

const DEFAULT_HEIGHT = 340;
const none: never[] = [];

export function Workspace() {
  const t = useT();
  const active = useActive();
  const { tabs, tabId, pickTab, closeTab, newTab, run, setWritable, show, askSave } = useApp();
  const connected = useApp((s) => !!(active && s.connected[active.id]));
  const writable = useApp((s) => !!(active && s.writable[active.id]));
  const tables = useApp((s) => (active && s.completion[active.id]) || none);
  const view = useRef<EditorView>(null);
  const objects = useObjects();
  const object = objects.tabs.find((o) => o.id === objects.activeId);
  const [height, setHeight] = useState(DEFAULT_HEIGHT);
  const [mode, setMode] = useState<"split" | "max" | "hidden">("split");
  const drag = useRef<{ y: number; height: number } | null>(null);
  const empty = !object && tabs.length === 0;
  const resize = (value: number) => { setHeight(Math.max(130, Math.min(window.innerHeight - 260, value))); setMode("split"); };

  return (
    <main className="main" style={{ gap: 0 }}>
      <section className="panel" style={object || empty ? { flex: 1 } : { flex: mode === "max" ? "none" : mode === "hidden" ? 1 : `0 1 ${height}px`, height: mode === "max" ? 51 : undefined }}>
        {/* With no tab open the bar holds nothing but Redis's key views. */}
        {(!empty || engineOf(active).keyValue) && (
          <div className="bar ebar">
            {engineOf(active).keyValue && <KeyViews />}
            <div className="etabs" role="tablist">
              {tabs.map((tab) => (
                <div key={tab.id} className={`etab ${!object && tab.id === tabId ? "on" : ""}`}>
                  <button className="nm" role="tab" aria-selected={!object && tab.id === tabId} onClick={() => pickTab(tab.id)}>
                    <Icon name="file" size={13} />
                    {tab.label}
                  </button>
                  <button className="x" aria-label={t("Close {0}", tab.label)} onClick={() => closeTab(tab.id)}>×</button>
                </div>
              ))}
              {objects.tabs.map((o) => (
                <div key={o.id} className={`etab ${o === object ? "on" : ""}`}>
                  <button className="nm" role="tab" aria-selected={o === object} title={`${o.schema}.${o.name}`} onClick={() => void openObject(o)}>
                    <Icon name="file" size={13} />
                    {o.name}
                  </button>
                  <button className="x" aria-label={t("Close {0}", o.name)} onClick={() => objects.close(o.id)}>×</button>
                </div>
              ))}
              {!empty && <button className="addtab" aria-label={t("New query tab")} title={`${t("New query")} (${modKey}T)`} onClick={newTab}>+</button>}
            </div>
            {!object && !empty && (
              <>
                <button className="btn sp" title={`${t("Save query")} (${modKey}S)`} aria-label={t("Save")} onClick={() => askSave(true)}><Icon name="bookmark" size={14} /></button>
                {/* A console command has no plan and no layout. */}
                {!engineOf(active).keyValue && (
                  <>
                    <button className="btn" disabled={!active || !worksWith(engineOf(active), "plan")} title={`${t("Explain query")} (${modKey}E)`} aria-label={t("Explain query")} onClick={() => show({ name: "plan" })}><Icon name="plan" size={14} /></button>
                    <button className="btn" title={t("Format query")} disabled={!worksWith(engineOf(active), "format")} onClick={() => view.current && formatEditor(view.current, engineOf(active).id)}>{t("Format")}</button>
                  </>
                )}
                <button className="btn pri" disabled={!connected} onClick={() => view.current && void run(textToRun(view.current))}>
                  <Icon name="run" size={14} />
                  {t("Run")}
                </button>
              </>
            )}
          </div>
        )}
        {object ? <ObjectView key={object.id} object={object} /> : (
          <>
            {active?.environment === "production" && !active.readOnly && (
              <div className="banner">
                <b>{t("Production")}</b>
                <span className="mu">{t(writable ? "Writing is enabled for this session." : "Read-only until you enable writing.")}</span>
                <button className="btn sp" disabled={!connected} onClick={() => void setWritable(!writable)}>
                  {t(writable ? "Back to read-only" : "Enable writing")}
                </button>
              </div>
            )}
            {empty ? <NoFile /> : (
              <>
                <SqlEditor tables={tables} viewRef={view} />
                {active && engineOf(active).id === "cassandra" && <CqlKeys key={active.id} connectionId={active.id} />}
              </>
            )}
          </>
        )}
      </section>
      {!object && !empty && (
        <>
          <div
            className="split" role="separator" aria-orientation="horizontal" aria-label={t("Resize editor and results")} aria-valuenow={height} tabIndex={0}
            onPointerDown={(e) => { e.preventDefault(); drag.current = { y: e.clientY, height }; e.currentTarget.setPointerCapture(e.pointerId); }}
            onPointerMove={(e) => drag.current && resize(drag.current.height + e.clientY - drag.current.y)}
            onPointerUp={() => (drag.current = null)}
            onDoubleClick={() => resize(DEFAULT_HEIGHT)}
            onKeyDown={(e) => {
              if (e.key === "ArrowUp" || e.key === "ArrowDown") { e.preventDefault(); resize(height + (e.key === "ArrowUp" ? -24 : 24)); }
            }}
          >
            <i />
          </div>
          <ResultsPanel mode={mode} setMode={setMode} />
        </>
      )}
    </main>
  );
}
