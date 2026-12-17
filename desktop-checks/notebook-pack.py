"""Assemble a reproducible, offline Python layer for the one-shot Linux guest."""
import hashlib
from pathlib import Path, PurePosixPath
import subprocess
import sys
import tarfile
import tempfile

PYTHON = "https://releases.astral.sh/github/python-build-standalone/releases/download/20261013/cpython-3.12.15%2B20261013-aarch64-unknown-linux-gnu-install_only_stripped.tar.gz"
DIGEST = "9467a99bacc7d90b64b02de7fa9ecfc99b72905e64e74f7ff6b460ad95cfed5a"
LOCK = Path(__file__).with_name("notebook-requirements.txt").resolve()


def entry(out, name, data, mode):
    name = str(name).encode() + b"\0"
    fields = [0, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(name), 0]
    out.write(b"070701" + "".join(f"{n:08x}" for n in fields).encode() + name)
    out.write(b"\0" * (-out.tell() % 4))
    out.write(data)
    out.write(b"\0" * (-out.tell() % 4))


def build(destination):
    destination = Path(destination).absolute()
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        package = root / "python.tar.gz"
        subprocess.run(["curl", "-q", "-fsSL", "--retry", "2", PYTHON, "-o", package], check=True)
        if hashlib.sha256(package.read_bytes()).hexdigest() != DIGEST:
            raise ValueError("Unexpected Python distribution")
        libs = root / "wheels"
        subprocess.run([
            "uv", "pip", "install", "--no-config", "--require-hashes", "--only-binary", ":all:",
            "--python-platform", "aarch64-unknown-linux-gnu", "--python-version", "3.12",
            "--target", libs, "-r", LOCK,
        ], cwd=root, check=True)
        # Python's CLI embeds libpython. Keep the standard library and offline
        # script renderer, leaving pip, the web editor and language server out.
        files = {}
        with tarfile.open(package) as archive:
            for member in archive:
                name = PurePosixPath(member.name)
                if not member.isfile() or any(p.startswith(".") for p in name.parts):
                    continue
                if member.name != "python/bin/python3.12" and not member.name.startswith("python/lib/python3.12/"):
                    continue
                if {"site-packages", "tkinter", "idlelib", "ensurepip", "__pycache__", "test", "tests"}.intersection(name.parts):
                    continue
                files[name] = archive.extractfile(member).read()
        for file in libs.rglob("*"):
            dest = file.relative_to(libs)
            if dest.parts[0] == "bin" or any(p.startswith(".") for p in dest.parts):
                continue
            if {"_static", "_lsp", "__pycache__", "tests"}.intersection(dest.parts):
                continue
            if file.name in {"RECORD", "INSTALLER", "REQUESTED", "uv_cache.json", "direct_url.json"}:
                continue
            if file.is_file() and not file.is_symlink():
                files[PurePosixPath("python/lib/python3.12/site-packages") / dest] = file.read_bytes()
        with destination.open("wb") as out:
            for name in sorted({d for path in files for d in path.parents if str(d) != "."}):
                entry(out, name, b"", 0o040755)
            for name, data in sorted(files.items()):
                entry(out, name, data, 0o100555 if name.name == "python3.12" else 0o100444)
            # glibc 2.41 includes librt and libutil in libc itself.
            for name in ("librt.so.1", "libutil.so.1"):
                entry(out, "usr/lib/aarch64-linux-gnu/" + name, b"libc.so.6", 0o120777)
            entry(out, "TRAILER!!!", b"", 0)
            out.write(b"\0" * (-out.tell() % 512))
    print(hashlib.sha256(destination.read_bytes()).hexdigest(), destination)


if __name__ == "__main__":
    build(sys.argv[1])
