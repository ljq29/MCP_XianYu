import { execFileSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { inject } from "postject";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const workDir = join(root, "build", "sea");
const releaseDir = join(root, "release");
const exeName = process.platform === "win32" ? "xianyu-mcp.exe" : "xianyu-mcp";
const exePath = join(releaseDir, exeName);
const bundleName = "bundle.cjs";
const blobName = "sea-prep.blob";
const seaConfigName = "sea-config.json";
const SEA_FUSE = "NODE_SEA_FUSE_fce680ab2cc467b6e072b8b5df1996b2";

rmSync(workDir, { recursive: true, force: true });
mkdirSync(workDir, { recursive: true });
mkdirSync(releaseDir, { recursive: true });

await build({
  entryPoints: [join(root, "src", "index.ts")],
  outfile: join(workDir, bundleName),
  bundle: true,
  platform: "node",
  format: "cjs",
  target: "node22",
  logLevel: "warning",
});

writeFileSync(
  join(workDir, seaConfigName),
  JSON.stringify(
    {
      main: bundleName,
      output: blobName,
      disableExperimentalSEAWarning: true,
    },
    null,
    2,
  ),
);
execFileSync(process.execPath, ["--experimental-sea-config", seaConfigName], {
  cwd: workDir,
  stdio: "inherit",
});

copyFileSync(process.execPath, exePath);
if (process.platform !== "win32") {
  chmodSync(exePath, 0o755);
}
if (process.platform === "darwin") {
  execFileSync("codesign", ["--remove-signature", exePath], { stdio: "inherit" });
}

await inject(exePath, "NODE_SEA_BLOB", readFileSync(join(workDir, blobName)), {
  sentinelFuse: SEA_FUSE,
  ...(process.platform === "darwin" ? { machoSegmentName: "NODE_SEA" } : {}),
});

const sizeMiB = (statSync(exePath).size / 1024 / 1024).toFixed(1);
console.log(`Built ${exePath} (${sizeMiB} MiB)`);
