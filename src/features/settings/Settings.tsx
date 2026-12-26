import { useEffect, useState, type ReactNode } from "react";
import { version } from "../../../package.json";
import { errorMessage } from "../../app/errors";
import { screens } from "../../app/screens";
import { isMac, keyLabel, shortcuts } from "../../app/shortcuts";
import { useApp, useT } from "../../app/store";
import { languages } from "../../i18n";
import { mascot, themes } from "../../theme";
import { useBackup } from "../backup/backup";
import { DownloadedTools } from "../backup/ToolDownload";
import { choose, options } from "../integration/options";
import { useIntegration } from "../integration/store";
import { EditorFont, Switch } from "./EditorFont";
import { UpdatePanel } from "../update/UpdatePanel";
import { useUpdate } from "../update/store";
import { when } from "../backup/backup";
import { usePreferences, type Preferences } from "./preferences";
import { Art } from "../../theme/Art";
import { engines } from "../../app/engines";

export const sections = [
  { id: "themes", title: "Themes", hint: "Applies to every screen", component: Themes },
  { id: "language", title: "Language", hint: "Applies to every screen. SQL and your data are never translated.", component: LanguageCards },
  { id: "editor", title: "Editor", hint: "How queries look and behave while you type", component: Editor },
  { id: "safety", title: "Connections and safety", hint: "Guard rails for your data", component: Safety },
  { id: "backups", title: "Backups", hint: "Defaults for new backups", component: Backups },
  { id: "updates", title: "Updates", hint: "Nothing installs without asking you", component: Updates },
  { id: "shortcuts", title: "Shortcuts", hint: isMac ? "macOS keys" : "Windows and Linux keys", component: Shortcuts },
  { id: "about", title: "About", hint: "", component: About },
];

const integration = { id: "integration", title: "System integration", hint: "How your Linux desktop opens .sql files and lists Teiú Studio", component: Integration };

export function Settings() {
  const t = useT();
  const [current, setCurrent] = useState(sections[0].id);
  // Only where there is something to set up, so not on macOS or Windows.
  const available = useIntegration((s) => s.status !== null);
  const listed = available ? [...sections.slice(0, -1), integration, sections[sections.length - 1]] : sections;
  const section = listed.find((s) => s.id === current) ?? listed[0];
  return (
    <>
      <aside className="side" style={{ gap: 2 }}>
        <div className="cap">{t("Settings")}</div>
        {listed.map((s) => (
          <button key={s.id} className="nav" aria-pressed={s.id === section.id} onClick={() => setCurrent(s.id)}>
            {t(s.title)}
          </button>
        ))}
      </aside>
      <main className="main">
        <section className="panel" style={{ flex: 1 }}>
          <div className="bar">
            <b>{t(section.title)}</b>
            {section.hint && <span className="mu">{t(section.hint)}</span>}
          </div>
          <div style={{ flex: 1, minHeight: 0, overflow: "auto" }}>
            <section.component />
          </div>
        </section>
      </main>
    </>
  );
}

const highContrast = (id: string) => id.startsWith("contrast");

function Themes() {
  const t = useT();
  const { theme, setTheme } = useApp();
  const groups = [
    { name: "Standard", list: themes.filter((x) => !highContrast(x.id)) },
    { name: "High contrast", list: themes.filter((x) => highContrast(x.id)) },
  ];
  return groups.map((group) => (
    <div key={group.name}>
      <div className="cap settings-cap">{t(group.name)}</div>
      <div className="themes">
        {group.list.map((x) => (
          // The theme's class gives the card that theme's colors.
          <button key={x.id} className={`theme-card t-${x.id}`} aria-pressed={x.id === theme} onClick={() => setTheme(x.id)}>
            <span className="preview">
              <Art svg={mascot(x.id)} />
              <span className="mono">
                <span><span className="k">SELECT</span> *</span>
                <span><span className="k">FROM</span> caatinga;</span>
              </span>
            </span>
            <span className="caption">
              <b>{t(x.name)}</b>
              {x.id === theme && <span className="k">{t("✓ In use")}</span>}
            </span>
          </button>
        ))}
      </div>
    </div>
  ));
}

function LanguageCards() {
  const t = useT();
  const { language, setLanguage } = useApp();
  return (
    <div className="language-cards">
      {languages.map((l) => (
        <button key={l.id} aria-pressed={l.id === language} onClick={() => setLanguage(l.id)}>
          <b lang={l.id}>{l.name}</b>
          {l.id === language && <small>{t("✓ In use")}</small>}
        </button>
      ))}
    </div>
  );
}

/** A setting; `pending` says the feature behind its control does not exist yet. */
function Row({ name, help, pending, children }: { name: string; help: string; pending?: boolean; children: ReactNode }) {
  const t = useT();
  return (
    <div className="set">
      <div style={{ flex: 1 }}>
        <b>{t(name)}</b>
        <div className="mu">
          {t(help)}
          {pending && ` · ${t("Not available yet")}`}
        </div>
      </div>
      {children}
    </div>
  );
}

interface SettingProps<K> { id: K; name: string; help: string; ready?: boolean }

type Flag = { [K in keyof Preferences]: Preferences[K] extends boolean ? K : never }[keyof Preferences];

/** Set `ready` once the app honors the preference. */
function Toggle({ id, name, help, ready = false }: SettingProps<Flag>) {
  const t = useT();
  const { values, set } = usePreferences();
  return (
    <Row name={name} help={help} pending={!ready}>
      <Switch label={t(name)} on={values[id]} disabled={!ready} onClick={() => set(id, !values[id])} />
    </Row>
  );
}

function Choice<K extends keyof Preferences>({ id, name, help, ready = false, options }: SettingProps<K> & { options: [Preferences[K], string][] }) {
  const t = useT();
  const { values, set } = usePreferences();
  return (
    <Row name={name} help={help} pending={!ready}>
      <div className="seg" role="group" aria-label={t(name)}>
        {options.map(([value, label]) => (
          <button key={label} aria-pressed={values[id] === value} disabled={!ready} onClick={() => set(id, value)}>
            {t(label)}
          </button>
        ))}
      </div>
    </Row>
  );
}

function Editor() {
  return (
    <>
      <EditorFont />
      <Choice ready id="indentWith" name="Indent using" help="What the Tab key inserts. To leave the editor, press Esc and then Tab" options={[["spaces", "Spaces"], ["tabs", "Tabs"]]} />
      <Choice ready id="tabWidth" name="Indent width" help="Columns per indent level" options={[[2, "2"], [4, "4"], [8, "8"]]} />
      <Toggle ready id="autocomplete" name="Autocomplete" help="Suggest tables, columns and keywords" />
      <Toggle ready id="uppercaseKeywords" name="Uppercase keywords" help="Applied when you press Format" />
      <Toggle ready id="wrapLines" name="Wrap long lines" help="Instead of scrolling sideways" />
    </>
  );
}

/** A guard that is always in force. */
function Guard({ name, help }: { name: string; help: string }) {
  const t = useT();
  return (
    <Row name={name} help={help}>
      <Switch label={t(name)} on disabled />
    </Row>
  );
}

function Safety() {
  const t = useT();
  return (
    <>
      <Guard name="Confirm risky statements" help="DROP, TRUNCATE, and UPDATE or DELETE without WHERE" />
      <Guard name="Production opens read-only" help="You switch to writing for one session at a time" />
      <Guard name="Review table edits before saving" help="Show the SQL that will run" />
      <Choice id="queryTimeout" name="Query timeout" help="Cancel queries that run longer" ready options={[[10, "10 s"], [30, "30 s"], [300, "5 min"], [null, "Off"]]} />
      <Choice id="idleDisconnect" name="Disconnect when idle" help="Close unused connections" ready options={[[10, "10 min"], [30, "30 min"], [null, "Never"]]} />
      <Row name="Passwords" help="Kept by your system, never in a Teiú Studio file">
        <span className="mono">{isMac ? "macOS Keychain" : t("Credential Manager or keyring")}</span>
      </Row>
    </>
  );
}

function Backups() {
  const t = useT();
  const show = useApp((s) => s.show);
  const folder = useBackup((s) => s.folder);
  useEffect(() => void useBackup.getState().load(), []);
  return (
    <>
      <Row name="Folder" help="Where backup files are saved">
        <span className="mono">{folder}</span>
        <button className="btn" onClick={() => void useBackup.getState().chooseFolder()}>{t("Choose…")}</button>
      </Row>
      <Row name="Schedule" help="Set for each connection in Backup and restore. Runs while Teiú Studio is open">
        <span className="mono">02:00</span>
      </Row>
      <Choice ready id="backupsToKeep" name="Backups to keep" help="For new schedules. Older scheduled backups are removed" options={[[7, "7"], [30, "30"], [null, "All"]]} />
      <Toggle ready id="compressBackups" name="Compress" help="Smaller files, slightly slower" />
      <Guard name="Verify after backing up" help="Check that the file can be read" />
      <Toggle ready id="encryptBackups" name="Encrypt with a password" help="You need the password to restore" />
      <Row name="Back up or restore" help="Run one now or bring data back" pending={!screens.backup}>
        <button className="btn" disabled={!screens.backup} onClick={() => show({ name: "backup" })}>{t("Open")}</button>
      </Row>
      <DownloadedTools />
    </>
  );
}

function Updates() {
  const t = useT();
  const language = useApp((s) => s.language);
  const { status, lastCheck, check } = useUpdate();
  const busy = ["checking", "downloading", "ready", "onQuit", "installing"].includes(status);
  return (
    <>
      <div className="set">
        <b style={{ flex: 1 }}>{t("Installed version")}</b>
        <span className="mono">{version}</span>
      </div>
      <div className="set">
        <div style={{ flex: 1 }}>
          <b>{t("Last check")}</b>
          <div className="mu">{lastCheck ? when(language, lastCheck) : t("Never")}</div>
        </div>
        {status === "current" && <span role="status">{t("You have the newest version.")}</span>}
        <button className="btn" disabled={busy} onClick={() => void check(true)}>{t(status === "checking" ? "Checking…" : "Check now")}</button>
      </div>
      <div className="settings-update">
        <UpdatePanel />
      </div>
      <Toggle ready id="autoUpdateCheck" name="Check for updates automatically" help="At launch and once a day" />
      <Toggle ready id="autoUpdateDownload" name="Download in the background" help="Never installs by itself" />
      <div className="set mu">{t("Checking only reads one file from GitHub.")}</div>
    </>
  );
}

function Integration() {
  const t = useT();
  const { status, busy, error, apply } = useIntegration();
  if (!status) return null;
  return (
    <>
      {options(status.kind).map(({ key, name, help, fixed }) => (
        <Row key={key} name={name} help={help}>
          <Switch label={t(name)} on={status.choices[key]} disabled={fixed || busy} onClick={() => void apply(choose(status.choices, key, !status.choices[key]))} />
        </Row>
      ))}
      {error && <div className="err" role="alert">{errorMessage(t, error)}</div>}
    </>
  );
}

function Shortcuts() {
  return shortcuts.map((s) => (
    <Row key={s.name} name={s.name} help={s.help} pending={!s.ready}>
      <span className="mono">{keyLabel(s.key)}</span>
    </Row>
  ));
}

function About() {
  const t = useT();
  const theme = useApp((s) => s.theme);
  return (
    <>
      <div className="about-head">
        <Art svg={mascot(theme)} height={96} />
        <div>
          <div style={{ fontSize: 32, fontWeight: 700, lineHeight: "36px" }}>Teiú Studio</div>
          <div style={{ color: "var(--accent)", fontWeight: 700 }}>{t("connect · query · manage")}</div>
        </div>
      </div>
      <div className="set">
        <b style={{ flex: 1 }}>{t("Version")}</b>
        <span className="mono">{version}</span>
      </div>
      <Row name="Runs on" help="Desktop">
        <span className="mono">Windows, Linux, macOS</span>
      </Row>
      <div className="set">
        <b style={{ flex: 1 }}>{t("Databases")}</b>
        <span className="mono">{engines.filter((e) => e.supported).map((e) => e.name).join(", ")}</span>
      </div>
    </>
  );
}
