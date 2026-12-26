/** The changelog section of a release, as the headings and items the dialog lists. */
export interface Group {
  title: string | null;
  items: string[];
}

const plain = (text: string) => text.replace(/\*\*|`/g, "");

export function noteGroups(notes: string): Group[] {
  const groups: Group[] = [];
  // A blank line ends an item; an indented line continues it.
  let open = false;
  const add = (title: string | null) => groups.push({ title, items: [] });
  for (const line of notes.split("\n")) {
    const text = line.trim();
    if (!text) open = false;
    else if (text.startsWith("#")) {
      add(plain(text.replace(/^#+\s*/, "")));
      open = false;
    } else if (/^[-*] /.test(line) || !open) {
      if (!groups.length) add(null);
      groups[groups.length - 1].items.push(plain(text.replace(/^[-*] /, "")));
      open = true;
    } else {
      const { items } = groups[groups.length - 1];
      items[items.length - 1] += ` ${plain(text)}`;
    }
  }
  return groups.filter((g) => g.items.length);
}
