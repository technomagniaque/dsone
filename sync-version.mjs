// Syncs the version from package.json → tauri.conf.json, Cargo.toml, PKGBUILD.
// Runs automatically via the npm "version" lifecycle hook.

import { readFileSync, writeFileSync } from "fs";

const { version } = JSON.parse(readFileSync("package.json", "utf8"));

// metainfo.xml keeps the history: its new entry is written by hand, first.
const metainfo = readFileSync(
  "data/io.github.technomagniaque.dsone.metainfo.xml",
  "utf8"
);
if (metainfo.match(/<release version="([^"]+)"/)?.[1] !== version) {
  console.error(
    `Add a dated <release version="${version}"> entry that says what changed, at the top of metainfo.xml, then run this again.`
  );
  process.exit(1);
}

// tauri.conf.json
const tauri = readFileSync("src-tauri/tauri.conf.json", "utf8");
writeFileSync(
  "src-tauri/tauri.conf.json",
  tauri.replace(/"version": "[^"]+"/, `"version": "${version}"`)
);

// Cargo.toml (only the package version, not dependency versions)
const cargo = readFileSync("src-tauri/Cargo.toml", "utf8");
writeFileSync(
  "src-tauri/Cargo.toml",
  cargo.replace(/^version = "[^"]+"/m, `version = "${version}"`)
);

// PKGBUILD
try {
  const pkgbuild = readFileSync("build-scripts/build/PKGBUILD", "utf8");
  writeFileSync(
    "build-scripts/build/PKGBUILD",
    pkgbuild.replace(/^pkgver=.+$/m, `pkgver=${version}`)
  );
  console.log(
    `Synced version ${version} → tauri.conf.json, Cargo.toml, PKGBUILD`
  );
} catch (e) {
  if (e.code !== "ENOENT") throw e;
  console.log(
    `Synced version ${version} → tauri.conf.json, Cargo.toml`
  );
  console.warn("PKGBUILD not found, skipping");
}
