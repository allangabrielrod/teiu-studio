/** Draws the diagram on a canvas of its own, so the picture does not depend on the window. */
import { CHAR, HEADER, PADDING, ROW, detail, extent, fit, type Box, type Point } from "./layout";

/** The theme tokens the picture uses. */
export const tokens = ["bg", "surface", "border", "border-strong", "text", "muted", "accent", "selected", "on-selected"] as const;
export type Colors = Record<(typeof tokens)[number], string>;

/** Larger canvases are refused or come out blank. */
const MAX_AREA = 16_000_000;
const MAX_SIDE = 16_000;
const FONT = "12.5px 'Fira Code', monospace";

export const themeColors = (element: Element): Colors => {
  const style = getComputedStyle(element);
  return Object.fromEntries(tokens.map((name) => [name, style.getPropertyValue(`--${name}`).trim()])) as Colors;
};

/** Twice the size on screen, less for a schema too large for that. */
export const scale = (width: number, height: number) =>
  Math.min(2, Math.sqrt(MAX_AREA / (width * height)), MAX_SIDE / width, MAX_SIDE / height);

export function paint(ctx: CanvasRenderingContext2D, boxes: Box[], lines: Point[][], colors: Colors) {
  const size = extent(boxes, lines);
  ctx.fillStyle = colors.bg;
  ctx.fillRect(0, 0, size.width, size.height);

  ctx.strokeStyle = colors.accent;
  ctx.lineWidth = 2;
  for (const [start, ...rest] of lines) {
    ctx.beginPath();
    ctx.moveTo(start.x, start.y);
    for (const point of rest) ctx.lineTo(point.x, point.y);
    ctx.stroke();
  }

  ctx.textBaseline = "middle";
  ctx.lineWidth = 1;
  for (const { table, x, y, width, height } of boxes) {
    const frame = () => {
      ctx.beginPath();
      ctx.roundRect(x, y, width, height, 8);
    };
    ctx.save();
    frame();
    ctx.clip();
    ctx.fillStyle = colors.surface;
    ctx.fillRect(x, y, width, height);
    ctx.fillStyle = colors.selected;
    ctx.fillRect(x, y, width, HEADER);
    ctx.font = `500 ${FONT}`;
    ctx.textAlign = "left";
    ctx.fillStyle = colors["on-selected"];
    ctx.fillText(fit(table.name, width - PADDING * 2), x + PADDING, y + HEADER / 2);
    ctx.font = FONT;
    table.columns.forEach((column, index) => {
      const top = y + HEADER + index * ROW;
      ctx.fillStyle = colors.border;
      ctx.fillRect(x, top, width, 1);
      const right = fit(detail(column), width - PADDING * 2);
      ctx.textAlign = "right";
      ctx.fillStyle = colors.muted;
      ctx.fillText(right, x + width - PADDING, top + ROW / 2);
      ctx.textAlign = "left";
      ctx.fillStyle = colors.text;
      ctx.fillText(fit(column.name, width - PADDING * 3 - right.length * CHAR), x + PADDING, top + ROW / 2);
    });
    ctx.restore();
    ctx.strokeStyle = colors["border-strong"];
    frame();
    ctx.stroke();
  }
}

export async function toPng(boxes: Box[], lines: Point[][], colors: Colors): Promise<Uint8Array> {
  await document.fonts.ready;
  const { width, height } = extent(boxes, lines);
  const factor = scale(width, height);
  const canvas = document.createElement("canvas");
  canvas.width = Math.floor(width * factor);
  canvas.height = Math.floor(height * factor);
  const ctx = canvas.getContext("2d")!;
  ctx.scale(factor, factor);
  paint(ctx, boxes, lines, colors);
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
  if (!blob) throw new Error("The image could not be created");
  return new Uint8Array(await blob.arrayBuffer());
}
