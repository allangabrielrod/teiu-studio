import { describe, expect, it } from "vitest";
import { translate } from ".";

describe("translate", () => {
  it("uses English as the source", () => {
    expect(translate("en-US", "Type {0} to continue", "shop_prod")).toBe("Type shop_prod to continue");
  });
  it("reads the design catalogs and the app's own strings", () => {
    expect(translate("pt-BR", "0 rows")).toBe("0 linhas");
    expect(translate("pt-BR", "Retry")).toBe("Tentar novamente");
  });
  it("falls back to English", () => {
    expect(translate("es", "no such string")).toBe("no such string");
  });
});
