import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {} });

const { sections, Settings } = await import("./Settings");
const { screens } = await import("../../app/screens");
const { themes } = await import("../../theme");

/** The markup of one section, as first shown. */
const render = (id: string) => renderToStaticMarkup(createElement(sections.find((s) => s.id === id)!.component));
const buttons = (html: string) => html.match(/<button[^>]*>/g) ?? [];

describe("Settings", () => {
  it("is registered as the settings screen", () => {
    // Act
    const entry = screens.settings;

    // Assert
    expect(entry?.component).toBe(Settings);
  });

  it("lists the sections in the side panel", () => {
    // Act
    const html = renderToStaticMarkup(createElement(Settings));

    // Assert
    const names = [...html.matchAll(/class="nav"[^>]*>([^<]+)</g)].map((m) => m[1]);
    expect(names).toEqual(["Themes", "Language", "Editor", "Connections and safety", "Backups", "Shortcuts", "About"]);
  });

  it("offers a preview card for every theme", () => {
    // Act
    const html = render("themes");

    // Assert
    expect(html.match(/class="theme-card /g)).toHaveLength(themes.length);
  });

  it("marks only the theme in use", () => {
    // Act
    const html = render("themes");

    // Assert
    const pressed = buttons(html).filter((b) => b.includes('aria-pressed="true"'));
    expect(pressed).toEqual([expect.stringContaining("t-teiu")]);
  });

  it("offers the four languages", () => {
    // Act
    const html = render("language");

    // Assert
    expect(buttons(html)).toHaveLength(4);
  });

  it("enables every editor control", () => {
    // Act
    const html = render("editor");

    // Assert
    expect(buttons(html).filter((b) => b.includes("disabled"))).toEqual([]);
  });

  it("does not let the safety guards be switched off", () => {
    // Act
    const html = render("safety");

    // Assert
    const guards = buttons(html).filter((b) => /aria-label="(Confirm risky statements|Production opens read-only|Review table edits before saving)"/.test(b));
    expect(guards).toEqual([
      expect.stringMatching(/aria-checked="true".*disabled/),
      expect.stringMatching(/aria-checked="true".*disabled/),
      expect.stringMatching(/aria-checked="true".*disabled/),
    ]);
  });

  it("offers the query timeout choices", () => {
    // Act
    const enabled = render("safety").match(/<button[^>]*>[^<]*<\/button>/g)!.filter((b) => !b.includes("disabled"));

    // Assert
    expect(["10 s", "30 s", "5 min", "Off"].filter((label) => enabled.some((b) => b.includes(`>${label}<`)))).toEqual(["10 s", "30 s", "5 min", "Off"]);
  });

  it("offers the idle disconnect choices", () => {
    // Act
    const enabled = render("safety").match(/<button[^>]*>[^<]*<\/button>/g)!.filter((b) => !b.includes("disabled"));

    // Assert
    expect(["10 min", "30 min", "Never"].filter((label) => enabled.some((b) => b.includes(`>${label}<`)))).toEqual(["10 min", "30 min", "Never"]);
  });

  it("does not let the verification of backups be switched off", () => {
    // Act
    const html = render("backups");

    // Assert
    const verify = buttons(html).filter((b) => b.includes('aria-label="Verify after backing up"'));
    expect(verify).toEqual([expect.stringMatching(/aria-checked="true".*disabled/)]);
  });

  it("lists every shortcut as working", () => {
    // Act
    const html = render("shortcuts");

    // Assert
    expect(html).not.toContain("Not available yet");
  });

  it("claims only the database that is supported", () => {
    // Act
    const html = render("about");

    // Assert
    expect(html).not.toMatch(/MySQL|SQL Server|Oracle|MongoDB|Redis|Cassandra/);
  });
});
