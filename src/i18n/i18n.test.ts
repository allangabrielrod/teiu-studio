import { describe, expect, it } from "vitest";
import { direction, translate } from ".";

describe("translate", () => {
  it("uses English as the source", () => {
    // Act
    const text = translate("en-US", "Type {0} to continue", "shop_prod");

    // Assert
    expect(text).toBe("Type shop_prod to continue");
  });

  it("reads the design catalogs", () => {
    // Act
    const text = translate("pt-BR", "0 rows");

    // Assert
    expect(text).toBe("0 linhas");
  });

  it("reads the app's own strings", () => {
    // Act
    const text = translate("pt-BR", "Retry");

    // Assert
    expect(text).toBe("Tentar novamente");
  });

  it("falls back to English", () => {
    // Act
    const text = translate("es", "no such string");

    // Assert
    expect(text).toBe("no such string");
  });

  it("reads Hebrew from the right", () => {
    // Act
    const side = direction("he");

    // Assert
    expect(side).toBe("rtl");
  });
});
