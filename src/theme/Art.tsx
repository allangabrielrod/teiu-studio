import { useLayoutEffect, useRef } from "react";

/**
 * The mascot, drawn as part of the page so that its animation can be resumed: when auto-play of
 * animated images is off, WebKit pauses it on the first frame, as an image or in the page.
 *
 * `svg` must be one of the bundled files from `mascot` or `walker`: it is inserted as markup.
 */
export function Art({ svg, height, className }: { svg: string; height?: number; className?: string }) {
  const host = useRef<HTMLSpanElement>(null);
  // Every render may insert the drawing again, and each new one starts out paused.
  useLayoutEffect(() => host.current?.querySelector("svg")?.unpauseAnimations?.());
  return <span ref={host} className={className ? `art ${className}` : "art"} style={{ height }} aria-hidden="true" dangerouslySetInnerHTML={{ __html: svg }} />;
}
