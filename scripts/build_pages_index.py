#!/usr/bin/env python3
"""Generate a static PEP 503 simple index for GitHub Pages from GitHub Release wheels.

Once deployed to https://<owner>.github.io/<repo>/simple/xianyu-mcp/, uvx supports
version specifiers and wildcard versions via --from (tested with uv 0.9.17):

  uvx --no-index --find-links https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/ --from "xianyu-mcp==0.3.*" xianyu-mcp stdio
  uvx --no-index --find-links https://ljq29.github.io/MCP_XianYu/simple/xianyu-mcp/ --from "xianyu-mcp==0.3.0" xianyu-mcp stdio

(--no-index keeps pip/uv away from the unrelated package named xianyu-mcp on PyPI.)
"""

import argparse
import html
import json
import os
import urllib.request
from pathlib import Path


def fetch_releases(repo: str, token: str) -> list[dict]:
    releases: list[dict] = []
    for page in (1, 2, 3):
        url = f"https://api.github.com/repos/{repo}/releases?per_page=100&page={page}"
        req = urllib.request.Request(
            url,
            headers={
                "Accept": "application/vnd.github+json",
                "User-Agent": "xianyu-mcp-pages-index-builder",
                **({"Authorization": f"Bearer {token}"} if token else {}),
            },
        )
        with urllib.request.urlopen(req, timeout=30) as resp:
            batch = json.loads(resp.read().decode("utf-8"))
        if not isinstance(batch, list) or not batch:
            break
        releases.extend(batch)
        if len(batch) < 100:
            break
    return [r for r in releases if not r.get("draft")]


def version_key(tag: str) -> tuple[int, ...]:
    cleaned = tag.lstrip("v")
    parts = []
    for seg in cleaned.split("."):
        num = ""
        for ch in seg:
            if ch.isdigit():
                num += ch
            else:
                break
        parts.append(int(num or "0"))
    return tuple(parts + [0] * (4 - len(parts)))


def build(repo: str, outdir: Path, pages_url: str, token: str) -> None:
    releases = fetch_releases(repo, token)
    wheels: list[tuple[tuple[int, ...], str, str]] = []
    for rel in releases:
        tag = rel.get("tag_name", "v0.0.0")
        for asset in rel.get("assets", []):
            name = asset.get("name", "")
            if not name.endswith(".whl"):
                continue
            url = asset.get("browser_download_url", "")
            digest = (asset.get("digest") or "").strip()
            if digest.lower().startswith("sha256:"):
                frag = "#sha256=" + digest.split(":", 1)[1]
            else:
                frag = ""
            wheels.append((version_key(tag), url + frag, name))

    wheels.sort(key=lambda item: item[0], reverse=True)
    # De-duplicate asset filenames, keep newest first occurrence.
    seen: set[str] = set()
    unique_wheels = []
    for entry in wheels:
        if entry[2] not in seen:
            seen.add(entry[2])
            unique_wheels.append(entry)

    simple_dir = outdir / "simple"
    proj_dir = simple_dir / "xianyu-mcp"
    proj_dir.mkdir(parents=True, exist_ok=True)

    (simple_dir / "index.html").write_text(
        '<!DOCTYPE html>\n<html><head><meta charset="utf-8"><title>Simple index</title></head>'
        '<body><a href="xianyu-mcp/">xianyu-mcp</a></body></html>\n',
        encoding="utf-8",
    )
    links = "\n".join(
        f'  <a href="{html.escape(u, quote=True)}">{html.escape(name)}</a><br/>'
        for _, u, name in unique_wheels
    )
    (proj_dir / "index.html").write_text(
        '<!DOCTYPE html>\n<html><head><meta charset="utf-8">'
        '<meta name="pypi:repository-version" content="1.0">'
        "<title>Links for xianyu-mcp</title></head>\n"
        f"<body>\n  <h1>Links for xianyu-mcp</h1>\n{links}\n</body></html>\n",
        encoding="utf-8",
    )

    index_url = f"{pages_url.rstrip('/')}/simple/xianyu-mcp/"
    root_html = f"""<!DOCTYPE html>
<html lang="zh-CN">
<head><meta charset="utf-8"><title>xianyu-mcp uvx distribution</title></head>
<body>
<h1>xianyu-mcp — uvx 一行下载运行索引</h1>
<p>本页索引指向 GitHub Release 上每次发布打包的平台 wheel（内含原生二进制），用 <code>--no-index</code> 保证不查询 PyPI。</p>
<ul>
  <li>通配跟最新 0.3 小版本：<pre>uvx --no-index --find-links {html.escape(index_url)} --from "xianyu-mcp==0.3.*" xianyu-mcp stdio</pre></li>
  <li>精确锁版本：<pre>uvx --no-index --find-links {html.escape(index_url)} --from "xianyu-mcp==0.3.0" xianyu-mcp stdio</pre></li>
  <li>跑 HTTP 服务：<pre>uvx --no-index --find-links {html.escape(index_url)} --from "xianyu-mcp==0.3.*" xianyu-mcp serve --listen 0.0.0.0:8788</pre></li>
  <li>GitHub Release 页面：<a href="https://github.com/{html.escape(repo)}/releases">Releases</a>，PEP 503 根索引：<a href="simple/">simple/</a>（共 {len(unique_wheels)} 个 wheel 文件）</li>
</ul>
</body>
</html>
"""
    (outdir / "index.html").write_text(root_html, encoding="utf-8")
    print(f"Generated Pages index with {len(unique_wheels)} wheel files at {index_url}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY", "ljq29/MCP_XianYu"))
    ap.add_argument("--outdir", type=Path, default=Path("site"))
    ap.add_argument("--pages-url", default="")
    args = ap.parse_args()
    pages_url = args.pages_url or f"https://{args.repo.split('/')[0]}.github.io/{args.repo.split('/')[1]}"
    build(args.repo, args.outdir, pages_url, os.environ.get("GITHUB_TOKEN", ""))
    assert (args.outdir / "simple" / "xianyu-mcp" / "index.html").exists()


if __name__ == "__main__":
    main()
