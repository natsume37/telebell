"""Check local assets. Only --draft and --image perform remote writes."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist"
REPO = "natsume37/telebell"


def output(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def push_image(archive, ref):
    # One named descriptor points to the two-platform index. Push it intact.
    with tempfile.TemporaryDirectory(dir=DIST) as tmp:
        with tarfile.open(archive) as tar:
            for item in tar:
                name = Path(item.name)
                if not item.isfile() or name.is_absolute() or ".." in name.parts:
                    raise ValueError("Unsafe OCI archive")
                dest = Path(tmp) / name
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(tar.extractfile(item).read())
        index = json.loads((Path(tmp) / "index.json").read_bytes())
        digest = index["manifests"][0]["digest"]
        subprocess.run(["crane", "push", tmp, ref], check=True)
        if output("crane", "digest", ref) != digest:
            raise RuntimeError("Registry digest mismatch")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--draft", action="store_true", help="upload checked assets to a GitHub draft")
    action.add_argument("--image", action="store_true", help="push the versioned multi-arch image to GHCR")
    args = parser.parse_args()
    subprocess.run([sys.executable, "tests/check_release.py"], cwd=ROOT, check=True)
    meta = output("cargo", "metadata", "--offline", "--locked", "--no-deps", "--format-version", "1")
    version = json.loads(meta)["packages"][0]["version"]
    tag = "v" + version
    ref = f"ghcr.io/{REPO}:{version}"
    sums = DIST / "SHA256SUMS"
    files = [sums] + [DIST / line.split("  ", 1)[1] for line in sums.read_text().splitlines()]
    if any(p.resolve() != p or not p.is_file() for p in files):
        raise SystemExit("Expected regular files inside dist")
    print(f"{REPO} {tag} ({len(files)} assets), {ref}", flush=True)
    if not (args.draft or args.image):
        return
    if output("git", "status", "--porcelain"):
        raise SystemExit("Commit the reviewed changes before release")
    if output("gh", "api", f"repos/{REPO}", "--jq", ".visibility") != "private":
        raise SystemExit("Unexpected repository visibility")
    remote = output("gh", "api", f"repos/{REPO}/commits/{tag}", "--jq", ".sha")
    if remote != output("git", "rev-parse", "HEAD"):
        raise SystemExit("Remote release tag must point to HEAD")
    if args.draft:
        subprocess.run(["gh", "release", "create", tag, "--repo", REPO, "--draft", "--verify-tag",
                        "--title", f"TeleBell {tag}", "--notes",
                        "下载对应系统与架构的压缩包，校验 SHA256SUMS 后解压。首次使用运行 "
                        "`telebell init` 和 `telebell run`。已部署服务可直接用 "
                        "`telebell send` 或下载单文件客户端。", *files], cwd=ROOT, check=True)
    else:
        push_image(DIST / f"telebell-{version}.oci.tar", ref)


if __name__ == "__main__":
    main()
