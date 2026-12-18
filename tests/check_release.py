"""Check the native archives, Docker archives, multi-platform OCI graph and hashes offline."""
import gzip
import hashlib
import io
import json
from pathlib import Path
import struct
import subprocess
import tarfile
import zipfile


def check(ok, what):
    if not ok:
        raise ValueError(what)


def sha(value):
    return hashlib.sha256(value).hexdigest()


def untar(data):
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        files = {}
        for item in archive:
            check(item.name not in files and not item.name.startswith("/") and
                  ".." not in Path(item.name).parts, item.name)
            if item.isdir():
                check(item.name == "data" and item.uid == item.gid == 65532 and
                      item.mode == 0o700, "data directory")
                files[item.name] = None
            else:
                check(item.isfile(), item.name)
                if item.name == "telebell":
                    check(item.mode == 0o755, "executable mode")
                files[item.name] = archive.extractfile(item).read()
        return files


def machine(data, platform, arm):
    if platform == "windows":
        offset = struct.unpack_from("<I", data, 60)[0]
        magic = data[offset:offset+4]
        check(data[:2] == b"MZ" and magic == b"PE\0\0", "PE signature")
        check(b"libunwind.dll" not in data.lower(), "libunwind.dll not bundled")
        return struct.unpack_from("<H", data, offset + 4)[0] == (0xaa64 if arm else 0x8664)
    if platform == "macos":
        check(data[:4] == b"\xcf\xfa\xed\xfe", "Mach-O signature")
        return struct.unpack_from("<I", data, 4)[0] == (0x100000c if arm else 0x1000007)
    check(data[:6] == b"\x7fELF\x02\x01", "ELF signature")
    if platform == "docker":
        off, = struct.unpack_from("<Q", data, 32)
        size, count = struct.unpack_from("<HH", data, 54)
        for i in range(count):
            kind, = struct.unpack_from("<I", data, off + i*size)
            check(kind not in (2, 3), "unexpected dynamic segment or interpreter")
    return struct.unpack_from("<H", data, 18)[0] == (183 if arm else 62)


root = Path(__file__).resolve().parents[1]
dist = root / "dist"
meta = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version", "1"
], cwd=root))
version = meta["packages"][0]["version"]
prefix = f"telebell-{version}"
tag = "telebell:" + version
checks = {}
expected = set()
for line in (dist / "SHA256SUMS").read_text().splitlines():
    digest, name = line.split("  ")
    check(Path(name).name == name and name not in checks, name)
    check(sha((dist / name).read_bytes()) == digest, name)
    checks[name] = digest


def read(name):
    expected.add(name)
    check(name in checks, "missing hash " + name)
    return (dist / name).read_bytes()


template = (root / "compose.yaml").read_text(encoding="utf-8")
image_line = next(line for line in template.splitlines() if line.strip().startswith("image:"))
expected_compose = template.replace(image_line, f"    image: ${{TELEBELL_IMAGE:-{tag}}}")
check(read("compose.yaml") == expected_compose.encode(), "Compose file or image version mismatch")
check(read("telebell.docker.toml") == (root / "telebell.docker.toml").read_bytes(), "Docker config")
for name in ("telebell.ts", "telebell.py"):
    check(read(name) == (root / "clients" / name).read_bytes(), name)

blobs = untar(read(prefix + ".oci.tar"))


def blob(desc):
    algorithm, value = desc["digest"].split(":")
    data = blobs["blobs/sha256/" + value]
    check(algorithm == "sha256" and len(data) == desc["size"] and sha(data) == value, value)
    return data


check(json.loads(blobs["oci-layout"])["imageLayoutVersion"] == "1.0.0", "OCI layout")
multi, = json.loads(blobs["index.json"])["manifests"]
check(multi["annotations"]["org.opencontainers.image.ref.name"] == tag, "OCI tag")
entries = json.loads(blob(multi))["manifests"]
check(len(entries) == 2, "platform count")
seen = set()
for entry in entries:
    arch = entry["platform"]["architecture"]
    seen.add(arch)
    arm = arch == "arm64"
    cpu = "aarch64" if arm else "x86_64"
    check(entry["platform"]["os"] == "linux", "platform")
    manifest = json.loads(blob(entry))
    config = blob(manifest["config"])
    attrs = json.loads(config)
    check(attrs["architecture"] == arch and attrs["os"] == "linux", "config architecture")
    check(attrs["config"]["User"] == "65532:65532" and
          attrs["config"]["Entrypoint"] == ["/telebell"], "image config")
    layer, = manifest["layers"]
    raw = gzip.decompress(blob(layer))
    check(attrs["rootfs"]["diff_ids"] == ["sha256:" + sha(raw)], "uncompressed digest")
    check(raw == (dist / "layers" / (arch + ".tar")).read_bytes(), "Dockerfile layer")
    image = untar(raw)
    check("data" in image and image["telebell.toml"] == read("telebell.docker.toml"), "image files")
    docker = untar(read(f"{prefix}-docker-{arch}.tar"))
    record, = json.loads(docker["manifest.json"])
    check(record["RepoTags"] == [tag] and docker[record["Config"]] == config, "Docker config")
    layer_name, = record["Layers"]
    check(docker[layer_name] == raw, "Docker uncompressed layer")

    for platform, triple in [("docker", "unknown-linux-musl"), ("linux", "unknown-linux-gnu"),
                             ("macos", "apple-darwin"), ("windows", "pc-windows-gnullvm")]:
        stem = f"{prefix}-{platform}-{arch}"
        if platform == "docker":
            files = image
        elif platform == "windows":
            with zipfile.ZipFile(io.BytesIO(read(stem + ".zip"))) as archive:
                files = {n: archive.read(n) for n in archive.namelist()}
        else:
            files = untar(read(stem + ".tar.gz"))
        filename = "telebell.exe" if platform == "windows" else "telebell"
        data = files[filename]
        check(machine(data, platform, arm), stem)
        check(data == (root / "target" / f"{cpu}-{triple}" / "release" / filename).read_bytes(), stem)
        check(all(bytes(root) not in item for item in files.values() if item), "local path " + stem)
        check("THIRD-PARTY.txt" in files, "notices")
        if platform != "docker":
            for name in ["README.md", "INTEGRATION.md", "telebell.example.toml",
                         "clients/telebell.ts", "clients/telebell.py"]:
                check(files[name] == (root / name).read_bytes(), name)
        print(stem, "OK")
check(seen == {"arm64", "amd64"}, "expected both platforms")
check(set(checks) == expected, "unexpected files in SHA256SUMS")
print("OCI graph, Docker archives and checksums OK")
