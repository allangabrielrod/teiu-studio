/**
 * The mascot, drawn as part of the page. As an image, the system can hold its animation on the
 * first frame, for example when auto-play of animated images is off.
 *
 * `svg` must be one of the bundled files from `mascot` or `walker`: it is inserted as markup.
 */
export function Art({ svg, height, className }: { svg: string; height?: number; className?: string }) {
  return <span className={className ? `art ${className}` : "art"} style={{ height }} aria-hidden="true" dangerouslySetInnerHTML={{ __html: svg }} />;
}
