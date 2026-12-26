// Writes latest.json, which the app reads to find updates, from the files of a release.
//   node scripts/latest-json.mjs <assets folder> <version> <owner/repo> <notes file>
import { existsSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

/** The file each updater target downloads. A bare target is the fallback of its system. */
function files() {
  const targets = {};
  for (const [arch, name] of [["x86_64", "x64"], ["aarch64", "arm64"]]) {
    targets[`darwin-${arch}`] = targets[`darwin-${arch}-app`] = `macos_${name}.app.tar.gz`;
    targets[`windows-${arch}`] = targets[`windows-${arch}-nsis`] = `windows_${name}.exe`;
    targets[`windows-${arch}-msi`] = `windows_${name}.msi`;
    targets[`linux-${arch}`] = targets[`linux-${arch}-appimage`] = `linux_${name}.AppImage`;
    targets[`linux-${arch}-deb`] = `linux_${name}.deb`;
    targets[`linux-${arch}-rpm`] = `linux_${name}.rpm`;
  }
  return targets;
}

/** `read` gives the size and signature of a release file, or nothing when the file or
 * its signature is not there. That fails the whole manifest: a partial one would leave
 * some systems without updates and nobody would notice. */
export function manifest(read, version, repository, notes, published) {
  const platforms = {};
  for (const [target, suffix] of Object.entries(files())) {
    const name = `teiu-studio_${version}_${suffix}`;
    const file = read(name);
    if (!file) throw new Error(`${name} or its signature is missing`);
    const url = `https://github.com/${repository}/releases/download/v${version}/${name}`;
    platforms[target] = { url, signature: file.signature.trim(), size: file.size };
  }
  return { version, notes: notes.trim(), pub_date: published, platforms };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const [folder, version, repository, notes] = process.argv.slice(2);
  const read = (name) => {
    const signature = join(folder, `${name}.sig`);
    if (!existsSync(join(folder, name)) || !existsSync(signature)) return null;
    return { size: statSync(join(folder, name)).size, signature: readFileSync(signature, "utf8") };
  };
  const written = manifest(read, version, repository, readFileSync(notes, "utf8"), new Date().toISOString());
  writeFileSync(join(folder, "latest.json"), `${JSON.stringify(written, null, 2)}\n`);
}
