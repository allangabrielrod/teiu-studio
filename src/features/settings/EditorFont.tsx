/** The "Editor font" card of Settings › Editor, with its preview. */
import { useEffect, useState, type ReactNode } from "react";
import { useT } from "../../app/store";
import { api } from "../../ipc";
import { bundledFonts, chosenFont, fontFound } from "./font";
import { FONT_SIZE, FONT_WEIGHTS, LINE_HEIGHTS, usePreferences, type Preferences } from "./preferences";

const heightNames = ["Compact", "Normal", "Relaxed"];
const weightNames = ["Regular", "Medium", "Bold", "Extra bold"];

export function Switch({ label, on, disabled, onClick }: { label: string; on: boolean; disabled?: boolean; onClick?: () => void }) {
  return (
    <button className="sw" role="switch" aria-checked={on} aria-label={label} disabled={disabled} onClick={onClick}>
      <i />
    </button>
  );
}

/** The families installed on this computer, but for the ones the app brings. */
function useInstalledFonts() {
  const [fonts, setFonts] = useState<string[]>([]);
  useEffect(() => {
    let shown = true;
    // Without the list, a font can still be typed by name.
    api.installedFonts().then((found) => shown && setFonts(found.filter((f) => !bundledFonts.includes(f))), () => {});
    return () => void (shown = false);
  }, []);
  return fonts;
}

function Segments({ label, values, names, value, onPick }: { label: string; values: readonly number[]; names: string[]; value: number; onPick(value: number): void }) {
  const t = useT();
  return (
    <div className="frow">
      <span>{t(label)}</span>
      <div className="seg" role="group" aria-label={t(label)}>
        {values.map((v, i) => (
          <button key={v} type="button" aria-pressed={v === value} onClick={() => onPick(v)}>{t(names[i])}</button>
        ))}
      </div>
    </div>
  );
}

function FlagRow({ label, help, on, onClick }: { label: string; help: string; on: boolean; onClick(): void }) {
  const t = useT();
  return (
    <div className="frow">
      <span>{t(label)}<small>{t(help)}</small></span>
      <Switch label={t(label)} on={on} onClick={onClick} />
    </div>
  );
}

/** A sample with the characters that tell fonts apart, indented as chosen. */
function Sample({ values }: { values: Preferences }) {
  const t = useT();
  const word = (text: string): ReactNode => <span className="k">{values.uppercaseKeywords ? text : text.toLowerCase()}</span>;
  // A dot for each space, or an arrow over the columns of a tab.
  const indent = <span className="ws">{values.indentWith === "tabs" ? "→".padEnd(values.tabWidth) : "·".repeat(values.tabWidth)}</span>;
  return (
    <div className="fprev">
      <div className="cap">{t("Preview")}</div>
      <div className="code">
        <pre>
          {word("SELECT")} id, total, status{"\n"}
          {word("FROM")} orders{"\n"}
          {word("WHERE")} total &gt;= 100{"\n"}
          {indent}{word("AND")} status != <span className="s">'void'</span>{"\n"}
          {indent}{word("AND")} data-&gt;&gt;'city' &lt;&gt; <span className="s">'Recife'</span>;{"\n"}
          <span className="c">{"-- 0O 1lI| {} [] () => ->"}</span>
        </pre>
      </div>
    </div>
  );
}

export function EditorFont() {
  const t = useT();
  const { values, set, restoreFont } = usePreferences();
  const installed = useInstalledFonts();
  const custom = values.fontFamily === "custom";
  // A chosen font that is no longer listed stays the chosen one.
  const others = custom || bundledFonts.includes(values.fontFamily) || installed.includes(values.fontFamily) ? installed : [values.fontFamily, ...installed];
  const missing = !fontFound(chosenFont(values));
  const size = values.fontSize;
  return (
    <div className="fcard">
      <div className="fhead">
        <b>{t("Editor font")}</b>
        <button type="button" className="btn" onClick={restoreFont}>{t("Restore defaults")}</button>
      </div>
      <div className="fgrid">
        <div className="fctl">
          <label className="frow">
            <span>{t("Font family")}</span>
            <select value={values.fontFamily} onChange={(e) => set("fontFamily", e.target.value)}>
              <optgroup label={t("Included with Teiú Studio")}>
                {bundledFonts.map((f) => <option key={f} value={f}>{f}</option>)}
              </optgroup>
              {others.length > 0 && (
                <optgroup label={t("Installed on this computer")}>
                  {others.map((f) => <option key={f} value={f}>{f}</option>)}
                </optgroup>
              )}
              <option value="custom">{t("Other installed font…")}</option>
            </select>
          </label>
          {custom && (
            <label className="frow">
              <span>{t("Font name")}</span>
              <input value={values.customFont} placeholder={t("Type the name as your system shows it")} spellCheck={false} autoCapitalize="off" autoComplete="off" onChange={(e) => set("customFont", e.target.value)} />
            </label>
          )}
          {missing && <div className="fwarn" role="alert">{t("This font was not found on this computer. Fira Code is used instead.")}</div>}
          <div className="frow">
            <span>{t("Font size")}</span>
            <div className="fstep">
              <button type="button" aria-label={t("Smaller")} disabled={size <= FONT_SIZE.min} onClick={() => set("fontSize", size - 1)}>−</button>
              <output>{`${size} px`}</output>
              <button type="button" aria-label={t("Larger")} disabled={size >= FONT_SIZE.max} onClick={() => set("fontSize", size + 1)}>+</button>
            </div>
          </div>
          <Segments label="Line height" values={LINE_HEIGHTS} names={heightNames} value={values.lineHeight} onPick={(v) => set("lineHeight", v)} />
          <Segments label="Weight" values={FONT_WEIGHTS} names={weightNames} value={values.fontWeight} onPick={(v) => set("fontWeight", v)} />
          <FlagRow label="Ligatures" help="Join symbols such as != and >= when the font supports it" on={values.ligatures} onClick={() => set("ligatures", !values.ligatures)} />
          <FlagRow label="Also use in result grids" help="Family only; grid size does not change" on={values.fontInGrids} onClick={() => set("fontInGrids", !values.fontInGrids)} />
        </div>
        <Sample values={values} />
      </div>
    </div>
  );
}
