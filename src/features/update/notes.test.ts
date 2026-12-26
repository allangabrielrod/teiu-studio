import { describe, expect, it } from "vitest";
import { noteGroups } from "./notes";

describe("release notes", () => {
  it("lists the items under their headings", () => {
    // Act
    const groups = noteGroups("### Added\n\n- One\n- Two\n\n### Fixed\n\n- Three\n");

    // Assert
    expect(groups).toEqual([{ title: "Added", items: ["One", "Two"] }, { title: "Fixed", items: ["Three"] }]);
  });

  it("joins the lines of a wrapped item", () => {
    // Act
    const [group] = noteGroups("- One that goes on\n  to a second line");

    // Assert
    expect(group.items).toEqual(["One that goes on to a second line"]);
  });

  it("drops the marks of the markdown", () => {
    // Act
    const [group] = noteGroups("- **New key** runs `SET`");

    // Assert
    expect(group.items).toEqual(["New key runs SET"]);
  });
});
