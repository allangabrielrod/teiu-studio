/**
 * Characters that show nothing, show as something else or move the text around them:
 * controls, format characters such as the bidirectional ones, unusual spaces and fillers.
 */
const unseen = /(\r\n)|[\p{C}\p{Z}\p{Default_Ignorable_Code_Point}\u2800]/gu;

/** The text with every such character written as its code point, so nothing in it is hidden. */
export function visible(text: string) {
  const parts = [];
  let from = 0;
  for (const match of text.matchAll(unseen)) {
    const [found, newline] = match;
    if (found === " " || found === "\n" || found === "\t") continue;
    parts.push(text.slice(from, match.index));
    from = match.index + found.length;
    const code = `U+${found.codePointAt(0)!.toString(16).toUpperCase().padStart(4, "0")}`;
    parts.push(newline ? "\n" : <span key={match.index} className="unseen">{code}</span>);
  }
  parts.push(text.slice(from));
  return parts;
}
