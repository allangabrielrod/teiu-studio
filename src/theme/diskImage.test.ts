/// <reference types="vite/client" />
import { describe, expect, it } from "vitest";
import config from "../../src-tauri/tauri.macos.conf.json";

const { dmg } = config.bundle.macOS;
const background = import.meta.glob<string>("../../src-tauri/dmg/*.tiff", { eager: true, query: "?url&inline", import: "default" });

/** Width and height of each image in the background file. */
function images(): [number, number][] {
  const inline = background[`../../src-tauri/${dmg.background}`];
  const file = Uint8Array.from(atob(inline.slice(inline.indexOf(",") + 1)), (c) => c.charCodeAt(0));
  const view = new DataView(file.buffer);
  const little = file[0] === 0x49;
  const u16 = (at: number) => view.getUint16(at, little);
  const u32 = (at: number) => view.getUint32(at, little);
  const found: [number, number][] = [];
  for (let directory = u32(4); directory; ) {
    const count = u16(directory);
    const tags = new Map<number, number>();
    for (let i = 0; i < count; i++) {
      const entry = directory + 2 + i * 12;
      // A short value sits at the start of its four bytes.
      tags.set(u16(entry), u16(entry + 2) === 3 ? u16(entry + 8) : u32(entry + 8));
    }
    found.push([tags.get(256)!, tags.get(257)!]);
    directory = u32(directory + 2 + count * 12);
  }
  return found;
}

describe("disk image window", () => {
  const { width, height } = dmg.windowSize;

  it("has a background of the window's size", () => {
    // Act
    const [first] = images();

    // Assert
    expect(first).toEqual([width, height]);
  });

  it("has a Retina image in the background", () => {
    // Act
    const [, second] = images();

    // Assert
    expect(second).toEqual([width * 2, height * 2]);
  });
});
