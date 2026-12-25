/** The width a cell needs to show what it holds, resize edges aside. */
export function contentWidth(cell: HTMLElement): number {
  const range = document.createRange();
  range.selectNodeContents(cell);
  const edge = [...cell.childNodes].findIndex((node) => node instanceof HTMLElement && node.classList.contains("rz"));
  if (edge >= 0) range.setEnd(cell, edge);
  // A JSON preview cuts its own text, which the range does not reach.
  const preview = cell.querySelector<HTMLElement>(".jcell");
  const hidden = preview ? Math.max(0, preview.scrollWidth - preview.clientWidth) : 0;
  const { paddingLeft, paddingRight } = getComputedStyle(cell);
  return Math.ceil((range.getBoundingClientRect?.().width ?? 0) + hidden + (parseFloat(paddingLeft) || 0) + (parseFloat(paddingRight) || 0)) + 2;
}
