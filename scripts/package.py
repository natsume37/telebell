"""Assemble prebuilt TeleBell releases locally. Python 3.9+, no network or Docker."""
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist"
ARCH = {"x86_64": "amd64", "aarch64": "arm64"}
PLATFORMS = {
    "linux": "unknown-linux-gnu",
    "macos": "apple-darwin",
    "windows": "pc-windows-gnullvm",
    "docker": "unknown-linux-musl",
}
OCI = "application/vnd.oci.image."


def sha(data):
    return hashlib.sha256(data).hexdigest()


def encode(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":")).encode()


def compress(data):
    out = io.BytesIO()
    with gzip.GzipFile(fileobj=out, mode="wb", mtime=0) as gz:
        gz.write(data)
    return out.getvalue()


def tar(files, *, layer=False):
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        if layer:
            info = tarfile.TarInfo("data")
            info.type = tarfile.DIRTYPE
            info.uid = info.gid = 65532
            info.mode = 0o700
            archive.addfile(info)
        for name, data in sorted(files.items()):
            info = tarfile.TarInfo(name)
            info.mode = 0o755 if name == "telebell" else 0o644
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    return out.getvalue()


def windows_zip(files):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as archive:
        for name, data in sorted(files.items()):
            info = zipfile.ZipInfo(name)
            info.create_system = 0
            archive.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED)
    return out.getvalue()


def cargo_metadata():
    packages = {}
    for system in PLATFORMS.values():
        for cpu in ARCH:
            raw = subprocess.check_output([
                "cargo", "metadata", "--format-version", "1", "--offline", "--locked",
                "--filter-platform", f"{cpu}-{system}",
            ], cwd=ROOT)
            data = json.loads(raw)
            for item in data["packages"]:
                packages[item["id"]] = item
    return packages.pop(data["resolve"]["root"])["version"], packages


def notices(packages):
    # Include build and test dependencies as well as runtime dependencies.
    text = [b"Third-party notices, including build dependencies. SQLite is public domain."]
    for _, pkg in sorted(packages.items()):
        base = Path(pkg["manifest_path"]).parent
        title = f'{pkg["name"]} {pkg["version"]}  {pkg["license"] or ""}'
        text.append(("\n===== " + title + " =====").encode())
        names = ("license", "licence", "copying", "copyright", "notice", "unlicense")
        files = [p for p in sorted(base.iterdir())
                 if p.name.lower().startswith(names) and p.is_file()]
        if not files:
            raise ValueError("Missing license for " + title)
        text.extend(p.read_bytes() for p in files)
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    docs = sysroot / "share/doc/rust"
    return {
        "THIRD-PARTY.txt": b"\n".join(text),
        "Rust-COPYRIGHT.html": (docs / "COPYRIGHT-library.html").read_bytes(),
        "Rust-APACHE.txt": (docs / "licenses/Apache-2.0.txt").read_bytes(),
        "Rust-MIT.txt": (docs / "licenses/MIT.txt").read_bytes(),
    }


def descriptor(blobs, kind, payload):
    digest = sha(payload)
    blobs["blobs/sha256/" + digest] = payload
    return {"mediaType": OCI + kind, "size": len(payload), "digest": "sha256:" + digest}


def image(arch, tag, layer, blobs):
    config = encode({
        "architecture": arch,
        "os": "linux",
        "config": {
            "User": "65532:65532", "Entrypoint": ["/telebell"], "WorkingDir": "/",
            "ExposedPorts": {"8787/tcp": {}},
            "Labels": {"org.opencontainers.image.source": "https://github.com/natsume37/telebell"},
        },
        "rootfs": {"type": "layers", "diff_ids": ["sha256:" + sha(layer)]},
        "history": [{"created_by": "TeleBell offline package"}],
    })
    manifest = {
        "schemaVersion": 2, "mediaType": OCI + "manifest.v1+json",
        "config": descriptor(blobs, "config.v1+json", config),
        "layers": [descriptor(blobs, "layer.v1.tar+gzip", compress(layer))],
    }
    entry = descriptor(blobs, "manifest.v1+json", encode(manifest))
    entry["platform"] = {"architecture": arch, "os": "linux"}

    # Single-platform docker load archive for engines without a multiarch store.
    name = sha(config) + ".json"
    layer_name = sha(layer) + "/layer.tar"
    docker = tar({
        name: config, layer_name: layer,
        "manifest.json": encode([{"Config": name, "RepoTags": [tag], "Layers": [layer_name]}]),
    })
    return entry, docker


def index(manifests):
    return encode({"schemaVersion": 2, "mediaType": OCI + "index.v1+json", "manifests": manifests})


def main():
    version, packages = cargo_metadata()
    common = notices(packages)
    docs = ("README.md", "INTEGRATION.md", "telebell.example.toml")
    clients = {f"clients/telebell.{ext}": (ROOT / "clients" / f"telebell.{ext}").read_bytes()
               for ext in ("ts", "py")}
    native = {**common, **clients, **{name: (ROOT / name).read_bytes() for name in docs}}
    zig_lib = Path(json.loads(subprocess.check_output(["zig", "env"]))["lib_dir"])
    musl = (zig_lib / "libc/musl/COPYRIGHT").read_bytes()
    llvm = (Path(os.environ["LLVM_MINGW"]) / "LICENSE.TXT").read_bytes()
    config = (ROOT / "telebell.docker.toml").read_bytes()
    prefix = f"telebell-{version}"
    tag = "telebell:" + version
    blobs, entries, checksums = {}, [], {}
    (DIST / "layers").mkdir(parents=True, exist_ok=True)

    def save(name, data):
        (DIST / name).write_bytes(data)
        checksums[name] = sha(data)

    for cpu, arch in ARCH.items():
        for platform, triple in PLATFORMS.items():
            filename = "telebell.exe" if platform == "windows" else "telebell"
            binary = (ROOT / "target" / f"{cpu}-{triple}" / "release" / filename).read_bytes()
            if bytes(ROOT) in binary:
                raise ValueError("Local build path detected. Compile with --remap-path-prefix.")
            stem = f"{prefix}-{platform}-{arch}"
            if platform == "docker":
                files = {**common, "telebell": binary, "telebell.toml": config, "musl.txt": musl}
                layer = tar(files, layer=True)
                (DIST / "layers" / (arch + ".tar")).write_bytes(layer)
                entry, archive = image(arch, tag, layer, blobs)
                entries.append(entry)
                save(stem + ".tar", archive)
            elif platform == "windows":
                save(stem + ".zip", windows_zip({**native, filename: binary, "LLVM.txt": llvm}))
            else:
                save(stem + ".tar.gz", compress(tar({**native, filename: binary})))

    multi = descriptor(blobs, "index.v1+json", index(entries))
    multi["annotations"] = {"org.opencontainers.image.ref.name": tag}
    blobs["index.json"] = index([multi])
    blobs["oci-layout"] = encode({"imageLayoutVersion": "1.0.0"})
    save(prefix + ".oci.tar", tar(blobs))
    for name, content in clients.items():
        save(Path(name).name, content)
    # Keep the downloaded Compose file in sync with the version in docker load.
    compose = (ROOT / "compose.yaml").read_text(encoding="utf-8")
    compose = re.sub(r"\$\{TELEBELL_IMAGE:-telebell:[^}]+\}", "${TELEBELL_IMAGE:-" + tag + "}", compose)
    save("compose.yaml", compose.encode("utf-8"))
    save("telebell.docker.toml", config)
    (DIST / "SHA256SUMS").write_text("".join(
        f"{value}  {name}\n" for name, value in sorted(checksums.items())), encoding="ascii")


if __name__ == "__main__":
    main()
