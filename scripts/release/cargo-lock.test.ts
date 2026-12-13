import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { sha256 } from "./artifact.ts";
import { refreshCargoLock } from "./cargo-lock.ts";

const registryVersion = "1.2.3";
const registryIndex = "sparse+https://fixture.invalid/index/";
const directories: string[] = [];
const run = (root: string, args: string[]) =>
  execFileSync("cargo", [...args, "--offline"], {
    cwd: root,
    encoding: "utf8",
    timeout: 120_000,
    maxBuffer: 64 * 1024 * 1024,
    stdio: ["ignore", "pipe", "pipe"],
  });

function writeRegistry(root: string) {
  mkdirSync(join(root, ".cargo"));
  writeFileSync(
    join(root, ".cargo", "config.toml"),
    `[registries.fixture]
index = "${registryIndex}"

[source.fixture]
registry = "${registryIndex}"
replace-with = "fixture-packages"

[source.fixture-packages]
directory = "vendor"
`,
  );
  const pkg = join(root, "vendor", "collision-dep");
  mkdirSync(join(pkg, "src"), { recursive: true });
  const manifest = `[package]\nname = "collision-dep"\nversion = "${registryVersion}"\nedition = "2021"\n[features]\nrc = []\n`;
  writeFileSync(join(pkg, "Cargo.toml"), manifest);
  writeFileSync(join(pkg, "src/lib.rs"), "");
  writeFileSync(
    join(pkg, ".cargo-checksum.json"),
    JSON.stringify({
      files: { "Cargo.toml": sha256(manifest), "src/lib.rs": sha256("") },
      package: "1".repeat(64),
    }),
  );
}

function fixture(version: string) {
  const root = mkdtempSync(join(tmpdir(), "lens-cargo-lock-"));
  directories.push(root);
  vi.stubEnv("CARGO_HOME", join(root, "cargo-home"));
  writeRegistry(root);
  const baseline = join(root, "baseline");
  const candidate = join(root, "candidate");
  for (const name of ["app", "local-dep"]) {
    mkdirSync(join(baseline, name, "src"), { recursive: true });
    writeFileSync(join(baseline, name, "src/lib.rs"), "");
  }
  writeFileSync(
    join(baseline, "Cargo.toml"),
    `[workspace]\nmembers = ["app", "local-dep"]\nresolver = "2"\n[workspace.package]\nversion = "${version}"\n`,
  );
  writeFileSync(
    join(baseline, "app/Cargo.toml"),
    `[package]\nname = "collision-app"\nversion.workspace = true\nedition = "2021"\n[dependencies]\nlocal_dep = { package = "collision-dep", path = "../local-dep" }\nregistry_dep = { package = "collision-dep", registry = "fixture", version = "=${registryVersion}" }\n`,
  );
  writeFileSync(
    join(baseline, "local-dep/Cargo.toml"),
    '[package]\nname = "collision-dep"\nversion.workspace = true\nedition = "2021"\n',
  );
  run(baseline, ["generate-lockfile"]);
  cpSync(baseline, candidate, { recursive: true });
  return { baseline, candidate, lock: readFileSync(join(baseline, "Cargo.lock"), "utf8") };
}

function bump(root: string, version: string) {
  const path = join(root, "Cargo.toml");
  writeFileSync(
    path,
    readFileSync(path, "utf8").replace(/^version = "[^"]+"$/mu, `version = "${version}"`),
  );
}

const sourced = (lock: string) =>
  lock
    .split("[[package]]")
    .filter((entry) => /^source = /mu.test(entry))
    .map((entry) => entry.trim())
    .sort();

afterEach(() => {
  vi.unstubAllEnvs();
  for (const path of directories.splice(0)) rmSync(path, { recursive: true, force: true });
});

describe("Cargo-owned workspace lock refresh", () => {
  it.each([
    ["different-version names", "0.2.0", "0.3.0"],
    ["equal-version names", registryVersion, "1.2.4"],
    ["bump into a registry version collision", "0.2.0", registryVersion],
  ])(
    "repairs real references for %s and preserves external packages",
    (_name, before, after) => {
      const { baseline, candidate, lock } = fixture(before);
      bump(candidate, after);
      // Reproduce the former package-version-only updater, leaving dependency IDs stale.
      const partial = lock
        .split("[[package]]")
        .map((entry) =>
          /^source = /mu.test(entry)
            ? entry
            : entry.replace(/^version = "[^"]+"$/mu, `version = "${after}"`),
        )
        .join("[[package]]");
      writeFileSync(join(candidate, "Cargo.lock"), partial);
      expect(() => run(candidate, ["metadata", "--locked", "--format-version", "1"])).toThrow(
        /--locked/u,
      );
      // The production candidate retains the trusted lock until Cargo refreshes it.
      writeFileSync(join(candidate, "Cargo.lock"), lock);
      const repaired = refreshCargoLock(baseline, candidate, true);
      expect(
        run(candidate, ["metadata", "--locked", "--all-features", "--format-version", "1"]),
      ).toContain('"resolve":');
      expect(repaired).toBe(readFileSync(join(candidate, "Cargo.lock"), "utf8"));
      expect(readFileSync(join(baseline, "Cargo.lock"), "utf8")).toBe(lock);
      expect(sourced(repaired)).toEqual(sourced(lock));
      expect(repaired).toContain(` "collision-dep ${after}"`);
      expect(repaired.includes(` "collision-dep ${registryVersion} (${registryIndex})"`)).toBe(
        after === registryVersion,
      );
    },
    120_000,
  );

  it("rejects changed external dependency features", () => {
    const { baseline, candidate } = fixture("0.2.0");
    bump(candidate, "0.3.0");
    const path = join(candidate, "app/Cargo.toml");
    writeFileSync(
      path,
      readFileSync(path, "utf8").replace(
        `version = "=${registryVersion}"`,
        `version = "=${registryVersion}", features = ["rc"]`,
      ),
    );
    expect(() => refreshCargoLock(baseline, candidate, true)).toThrow(
      "changed dependency resolution",
    );
  }, 120_000);

  it("rejects a sourced checksum mismatch", () => {
    const { baseline, candidate, lock } = fixture("0.2.0");
    bump(candidate, "0.3.0");
    writeFileSync(
      join(baseline, "Cargo.lock"),
      lock.replace(/^checksum = "[^"]+"$/mu, `checksum = "${"0".repeat(64)}"`),
    );
    expect(() => refreshCargoLock(baseline, candidate, true)).toThrow(/checksum/iu);
  }, 120_000);

  it("compares sourced identities structurally across equivalent TOML formatting", () => {
    const { baseline, candidate, lock } = fixture("0.2.0");
    bump(candidate, "0.3.0");
    const formatted = lock
      .replaceAll("[[package]]", "[[ package ]] # entry")
      .replaceAll(/^source = "([^"\n]+)"$/gmu, "\"source\"='$1' # source")
      .replaceAll(/^checksum = "([^"\n]+)"$/gmu, "\"checksum\"='$1' # checksum");
    writeFileSync(join(baseline, "Cargo.lock"), formatted);
    expect(refreshCargoLock(baseline, candidate, true)).toContain('version = "0.3.0"');
    expect(readFileSync(join(baseline, "Cargo.lock"), "utf8")).toBe(formatted);
  }, 120_000);

  it("requires a separate candidate", () => {
    expect(() => refreshCargoLock(tmpdir(), tmpdir(), true)).toThrow("isolated candidate");
  });
});
