#!/usr/bin/env python3
"""Build platform wheels embedding the native xianyu-mcp binary (stdlib only).

After release, users can run uvx directly against the wheel URL without installing
or publishing to PyPI (--no-index prevents any PyPI lookup, even though PyPI has an
unrelated package named xianyu-mcp):

  uvx --no-index --from https://github.com/ljq29/MCP_XianYu/releases/download/v0.3.1/xianyu_mcp-0.3.1-py3-none-win_amd64.whl xianyu-mcp stdio
  uvx --no-index --find-links https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/ --from "xianyu-mcp==0.3.*" xianyu-mcp stdio
"""

import argparse
import base64
import hashlib
import io
import zipfile
from pathlib import Path

INIT_PY = '''import os
import subprocess
import sys
from pathlib import Path


def main() -> int:
    bin_name = "xianyu-mcp.exe" if os.name == "nt" else "xianyu-mcp"
    exe = str(Path(__file__).resolve().parent / bin_name)
    if os.name != "nt":
        try:
            os.chmod(exe, 0o755)
        except OSError:
            pass
        os.execv(exe, [exe] + sys.argv[1:])
        return 0
    return subprocess.call([exe] + sys.argv[1:])
'''

PLATFORMS = {
    "windows-x64": {
        "bin_name": "xianyu-mcp.exe",
        "tags": ["py3-none-win_amd64"],
        "tag_suffix": "py3-none-win_amd64",
    },
    "linux-x64": {
        "bin_name": "xianyu-mcp",
        # Multi-platform tag set: musl static binary runs on both glibc and musl Linux.
        "tags": [
            "py3-none-manylinux_2_17_x86_64",
            "py3-none-manylinux2014_x86_64",
            "py3-none-musllinux_1_2_x86_64",
        ],
        "tag_suffix": "py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.musllinux_1_2_x86_64",
    },
}


def b64_digest(data: bytes) -> str:
    return "sha256=" + base64.urlsafe_b64encode(hashlib.sha256(data).digest()).decode().rstrip("=")


def zip_write(zf: zipfile.ZipFile, arcname: str, data: bytes, executable: bool = False) -> None:
    info = zipfile.ZipInfo(arcname, date_time=(1980, 1, 1, 0, 0, 0))
    info.compress_type = zipfile.ZIP_DEFLATED
    info.create_system = 3
    info.external_attr = ((0o100755 if executable else 0o100644) << 16)
    zf.writestr(info, data)


def build_wheel(binary: Path, platform: str, version: str, outdir: Path) -> Path:
    cfg = PLATFORMS[platform]
    dist_info = f"xianyu_mcp-{version}.dist-info"
    tags_lines = "\n".join(f"Tag: {t}" for t in cfg["tags"])
    wheel_meta = f"Wheel-Version: 1.0\nGenerator: xianyu-mcp-build\nRoot-Is-Purelib: false\n{tags_lines}\n"
    metadata = (
        "Metadata-Version: 2.1\n"
        "Name: xianyu-mcp\n"
        f"Version: {version}\n"
        "Summary: Xianyu HTTP and stdio MCP server powered by ego-bridge (native binary wheel)\n"
        "License: MIT\n"
        "Requires-Python: >=3.8\n"
        "Project-URL: Source, https://github.com/ljq29/MCP_XianYu\n"
    )
    entry_points = "[console_scripts]\nxianyu-mcp = xianyu_mcp_native:main\n"

    files: list[tuple[str, bytes]] = [
        ("xianyu_mcp_native/__init__.py", INIT_PY.encode("utf-8")),
        (f"xianyu_mcp_native/{cfg['bin_name']}", binary.read_bytes()),
        (f"{dist_info}/METADATA", metadata.encode("utf-8")),
        (f"{dist_info}/WHEEL", wheel_meta.encode("utf-8")),
        (f"{dist_info}/entry_points.txt", entry_points.encode("utf-8")),
    ]

    record_lines = [f"{name},{b64_digest(data)},{len(data)}" for name, data in files]
    record_lines.append(f"{dist_info}/RECORD,,")
    record_data = ("\n".join(record_lines) + "\n").encode("utf-8")
    files.append((f"{dist_info}/RECORD", record_data))

    outdir.mkdir(parents=True, exist_ok=True)
    wheel_path = outdir / f"xianyu_mcp-{version}-{cfg['tag_suffix']}.whl"
    with zipfile.ZipFile(wheel_path, "w") as zf:
        for name, data in files:
            zip_write(zf, name, data, executable=name.startswith("xianyu_mcp_native/xianyu-mcp"))
    return wheel_path


def self_test() -> None:
    import tempfile

    with tempfile.TemporaryDirectory() as td:
        tmp = Path(td)
        fake_bin = tmp / "fake.exe"
        fake_bin.write_bytes(b"MZ-fake-binary-payload")
        whl = build_wheel(fake_bin, "windows-x64", "0.3.1", tmp / "out")
        assert whl.name == "xianyu_mcp-0.3.1-py3-none-win_amd64.whl"
        with zipfile.ZipFile(whl) as zf:
            assert zf.testzip() is None
            names = zf.namelist()
            di = "xianyu_mcp-0.3.1.dist-info"
            assert f"{di}/RECORD" in names and f"{di}/WHEEL" in names
            record = zf.read(f"{di}/RECORD").decode("utf-8")
            for line in record.strip().splitlines()[:-1]:
                arc, digest, size = line.split(",")
                data = zf.read(arc)
                assert b64_digest(data) == digest and str(len(data)) == size
            assert "Root-Is-Purelib: false" in zf.read(f"{di}/WHEEL").decode()
        lin = build_wheel(fake_bin, "linux-x64", "0.3.1", tmp / "out")
        assert "manylinux" in lin.name and "musllinux" in lin.name
    print("build_wheels self-test OK")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--binary", type=Path)
    ap.add_argument("--platform", choices=sorted(PLATFORMS))
    ap.add_argument("--version")
    ap.add_argument("--outdir", type=Path, default=Path("dist-wheels"))
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()

    if args.self_test:
        self_test()
        return
    if not (args.binary and args.platform and args.version):
        ap.error("--binary, --platform and --version are required unless --self-test is used")
    out = build_wheel(args.binary, args.platform, args.version, args.outdir)
    sha = hashlib.sha256(out.read_bytes()).hexdigest()
    print(f"{out} sha256={sha}")


if __name__ == "__main__":
    main()
