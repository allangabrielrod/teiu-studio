import { isMac } from "../app/shortcuts";
import { api } from "../ipc";

const icons = import.meta.glob<string>("../assets/Icons/themes/*.svg", { eager: true, query: "?url&no-inline", import: "default" });

const SIZE = 512;

/** macOS icons keep the platform margin; the Windows and Linux ones fill the tile. */
export function appIcon(theme: string, mac = isMac): string {
  const file = (id: string) => icons[`../assets/Icons/themes/${id}${mac ? "-macos" : ""}.svg`];
  return file(theme) ?? file("teiu");
}

/** The system takes raster icons only. */
async function drawPng(url: string): Promise<Uint8Array> {
  const image = new Image();
  image.src = url;
  await image.decode();
  const canvas = Object.assign(document.createElement("canvas"), { width: SIZE, height: SIZE });
  canvas.getContext("2d")!.drawImage(image, 0, 0, SIZE, SIZE);
  const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, "image/png"));
  return new Uint8Array(await blob!.arrayBuffer());
}

let latest = 0;

/** Gives the running app the theme's icon. A failure keeps the icon it already has. */
export async function showThemeIcon(theme: string, draw = drawPng): Promise<void> {
  const request = ++latest;
  try {
    const png = await draw(appIcon(theme));
    // Drawing an older theme can finish after a newer one.
    if (request === latest) await api.setAppIcon(png);
  } catch {
    // The icon is decoration: there is nothing for the user to do about it.
  }
}
