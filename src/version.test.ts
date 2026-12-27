import { describe, expect, it } from "vitest";
import pkgbuild from "../build-scripts/build/PKGBUILD?raw";
import metainfo from "../data/io.github.technomagniaque.dsone.metainfo.xml?raw";
import nix from "../nix/package.nix?raw";
import packageJson from "../package.json?raw";
import snap from "../snap/snapcraft.yaml?raw";
import cargoLock from "../src-tauri/Cargo.lock?raw";
import cargoToml from "../src-tauri/Cargo.toml?raw";
import tauriConf from "../src-tauri/tauri.conf.json?raw";

const { version } = JSON.parse(packageJson) as { version: string };

describe("the version", () => {
  it.each([
    ["tauri.conf.json", tauriConf, /"version": "([^"]+)"/],
    ["Cargo.toml", cargoToml, /^version = "([^"]+)"/m],
    ["Cargo.lock", cargoLock, /name = "sone"\nversion = "([^"]+)"/],
    ["PKGBUILD", pkgbuild, /^pkgver=(.+)$/m],
    ["metainfo.xml", metainfo, /<release version="([^"]+)"/],
  ])("is the one of package.json in %s", (_name, text, pattern) => {
    expect(text.match(pattern)?.[1]).toBe(version);
  });

  it("is read, not copied, by the nix and snap packages", () => {
    expect(nix).toContain("../src-tauri/tauri.conf.json");
    expect(snap).toContain("require('./package.json').version");
  });

  it("comes with a dated entry that says what changed", () => {
    const releases = [
      ...metainfo.matchAll(
        /<release version="([^"]+)" date="(\d{4}-\d\d-\d\d)">([\s\S]*?)<\/release>/g,
      ),
    ];
    const names = releases.map((release) => release[1]);
    expect(new Set(names).size).toBe(names.length);
    expect(names[0]).toBe(version);
    expect(releases[0][3]).toMatch(/<p>[^<]{20,}<\/p>/);
  });
});
