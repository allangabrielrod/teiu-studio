import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { JsonInput } from "./JsonInput";

describe("the JSON textarea", () => {
  it("colors a key behind the text being typed", () => {
    // Act
    const html = renderToStaticMarkup(createElement(JsonInput, { value: '{"a":1}', onChange: () => {} }));

    // Assert
    expect(html).toContain('<span class="tk">&quot;a&quot;</span>');
  });
});
