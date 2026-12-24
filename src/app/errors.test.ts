import { describe, expect, it } from "vitest";
import { translate } from "../i18n";
import type { DbError } from "../ipc";
import { errorDetail, errorMessage } from "./errors";

const t = (key: string, ...args: (string | number)[]) => translate("pt-BR", key, ...args);
const error = (fields: Partial<DbError>): DbError => ({ kind: "other", message: "", detail: null, hint: null, line: null, ...fields });

describe("errorMessage", () => {
  it("translates the app's message and fills in its arguments", () => {
    // Arrange
    const failed = error({ message: "Line {0}: a quote is not closed", args: ["3"] });

    // Act
    const message = errorMessage(t, failed);

    // Assert
    expect(message).toBe("Linha 3: há aspas não fechadas");
  });

  it("keeps the server's message as it came", () => {
    // Arrange
    const failed = error({ message: 'ERROR: syntax error at or near "{0}"' });

    // Act
    const message = errorMessage(t, failed);

    // Assert
    expect(message).toBe('ERROR: syntax error at or near "{0}"');
  });
});

describe("errorDetail", () => {
  it("translates the app's detail around the server's own words", () => {
    // Arrange
    const failed = error({ detail: "Rows {0} to {1} of the file. {2}", detailArgs: ["1", "500", "Key (id)=(1) already exists."] });

    // Act
    const detail = errorDetail(t, failed);

    // Assert
    expect(detail).toBe("Linhas 1 a 500 do arquivo. Key (id)=(1) already exists.");
  });

  it("keeps a detail without arguments as it came", () => {
    // Arrange
    const failed = error({ detail: "Retry" });

    // Act
    const detail = errorDetail(t, failed);

    // Assert
    expect(detail).toBe("Retry");
  });
});
