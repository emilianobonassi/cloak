"""Build a native Cloak Dev T archive from local dependencies, without installing it."""

import argparse
import gzip
import hashlib
import json
import os
import platform
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
ICONS = ROOT / "windows/src-tauri/icons"
TARGETS = {
    "x86_64-unknown-linux-gnu": ("linux", "amd64"),
    "aarch64-unknown-linux-gnu": ("linux", "arm64"),
    "x86_64-pc-windows-msvc": ("windows", "amd64"),
}
PROGRAMS = {
    "desktop-gpui": "cloak-desktop",
    "desktop-agent": "cloak-agent",
    "guest/near": "near/cloak-near",
    "guest/sender": "sender/cloak-sender",
}


def native_target():
    arch = {"amd64": "x86_64", "arm64": "aarch64"}.get(
        platform.machine().lower(), platform.machine().lower()
    )
    if sys.platform == "linux":
        return f"{arch}-unknown-linux-gnu"
    if sys.platform == "win32":
        return f"{arch}-pc-windows-msvc"


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def compiler_environment(target, target_dir):
    # Rust panic locations and C's __FILE__ otherwise embed absolute paths.
    env = os.environ.copy()
    cargo_home = Path(env.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    mappings = [f"{ROOT}=/cloak", f"{target_dir}=/build", f"{cargo_home}=/cargo"]
    suffix = target.replace("-", "_")
    target_flags = env.get(f"CARGO_TARGET_{suffix.upper()}_RUSTFLAGS", "")
    prior = env.get("RUSTFLAGS", target_flags).split()
    if "CARGO_ENCODED_RUSTFLAGS" in env:
        prior = env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
    if target.endswith("-windows-msvc"):
        # Link the VC++ runtime statically in the Rust programs.
        prior.extend(["-C", "target-feature=+crt-static"])
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(
        prior + [f"--remap-path-prefix={item}" for item in mappings]
    )
    if target.endswith("-linux-gnu"):
        env["CC_SHELL_ESCAPED_FLAGS"] = "1"
        flags = "CFLAGS_" + suffix
        remap = shlex.join([f"-ffile-prefix-map={item}" for item in mappings])
        env[flags] = (env.get(flags, "") + " " + remap).strip()
    return env


def resources(work, version):
    # GPUI provides the application manifest and loads icon group 1.
    shutil.copyfile(ICONS / "icon.ico", work / "Cloak.ico")
    rc = (HERE / "windows/Cloak.rc").read_text(encoding="utf-8")
    rc = rc.replace("@numbers@", version.replace(".", ",") + ",0").replace("@version@", version)
    (work / "Cloak.rc").write_text(rc, encoding="utf-8")
    subprocess.run(["rc.exe", "/nologo", "/fo", "Cloak.res", "Cloak.rc"], cwd=work, check=True)
    return ["--", "-C", "link-arg=/MANIFEST:NO", "-C", f"link-arg={work / 'Cloak.res'}"]


def dependencies(metadata):
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    pending, used = [metadata["resolve"]["root"]], set()
    while pending:
        package = pending.pop()
        if package in used:
            continue
        used.add(package)
        for dep in nodes[package]["deps"]:
            if any(kind["kind"] is None for kind in dep["dep_kinds"]):
                pending.append(dep["pkg"])
    return {
        p["name"] + " " + p["version"]: p
        for p in metadata["packages"]
        if p["id"] in used and p["source"]
    }


def notices(folder, packages, go):
    folder.mkdir()
    for src in (ROOT / "desktop-gpui/notices").glob("*.txt"):
        shutil.copyfile(src, folder / src.name)
    goroot = subprocess.check_output(["go", "env", "GOROOT"], text=True, env=go).strip()
    shutil.copyfile(Path(goroot) / "LICENSE", folder / "Go.txt")
    texts = {}
    with (folder / "Native libraries.txt").open("w", encoding="utf-8", newline="\n") as out:
        for key, package in sorted(packages.items()):
            out.write(f"{key}    {package['license'] or ''}\n")
            directory = Path(package["manifest_path"]).parent
            for path in sorted(directory.iterdir()):
                if (
                    path.name.upper().startswith(("LICENSE", "LICENCE", "NOTICE", "COPYING"))
                    and path.is_file()
                ):
                    text = path.read_text(encoding="utf-8", errors="replace").strip()
                    if text:
                        texts.setdefault(text, []).append(key)
        for text, names in texts.items():
            out.write("\n\n" + ", ".join(names) + "\n\n" + text + "\n")


def runtimes(source, bin_dir, suffix):
    # Take only the executable, its shared libraries and license files. Never copy
    # a Tor data directory, model library or other state from the staging tree.
    for name in ["tor/tor", "llama-runtime/llama-server", "cloak-transcribe"]:
        rel = Path(name + suffix)
        if not (source / rel).is_file():
            continue
        (bin_dir / rel.parent).mkdir(exist_ok=True)
        shutil.copyfile(source / rel, bin_dir / rel)
        (bin_dir / rel).chmod(0o755)
        if name == "cloak-transcribe":
            shutil.copyfile(source / "cloak-voice-base.bin", bin_dir / "cloak-voice-base.bin")
            for notice in source.iterdir():
                if notice.name.startswith(("LICENSE-", "NOTICE-")) and notice.is_file():
                    shutil.copyfile(notice, bin_dir / notice.name)
            continue
        for directory in [rel.parent, rel.parent / "vulkan"]:
            for item in (source / directory).glob("*"):
                if not item.is_file():
                    continue
                library = (
                    item.suffix.lower() == ".dll"
                    if suffix
                    else re.search(r"\.so(?:\.\d+)*$", item.name)
                )
                if library or item.name.upper().startswith(("LICENSE", "NOTICE", "COPYING")):
                    (bin_dir / directory).mkdir(exist_ok=True)
                    dest = bin_dir / directory / item.name
                    # Preserve same-folder shared library aliases in the Linux tarball.
                    if (
                        not suffix
                        and library
                        and item.is_symlink()
                        and item.readlink().parent == Path(".")
                    ):
                        dest.symlink_to(item.readlink())
                    else:
                        shutil.copyfile(item, dest)


def archive(folder, path, windows):
    files = [file for file in sorted(folder.rglob("*")) if file.is_file()]
    if windows:
        with zipfile.ZipFile(path, "w") as archive:
            for file in files:
                info = zipfile.ZipInfo(file.relative_to(folder.parent).as_posix())
                info.compress_type = zipfile.ZIP_DEFLATED
                info.create_system = 0
                info.external_attr = 32
                with file.open("rb") as src, archive.open(info, "w") as dst:
                    shutil.copyfileobj(src, dst)
    else:
        with (
            path.open("wb") as stream,
            gzip.GzipFile(filename="", mode="wb", fileobj=stream, mtime=0) as compressed,
        ):
            with tarfile.open(fileobj=compressed, mode="w|") as archive:
                for file in files:
                    info = tarfile.TarInfo(file.relative_to(folder.parent).as_posix())
                    if file.is_symlink():
                        info.type = tarfile.SYMTYPE
                        info.linkname = str(file.readlink())
                        info.mode = 0o777
                        archive.addfile(info)
                        continue
                    info.mode = 0o755 if file.stat().st_mode & 0o111 else 0o644
                    info.size = file.stat().st_size
                    with file.open("rb") as src:
                        archive.addfile(info, src)


# The guest has its own runtime dependencies. Fetch their notices only in the
# explicit online preparation step. The normal build uses the local cache.
GUEST_NOTICES = [
    (
        "Node.txt",
        "https://raw.githubusercontent.com/nodejs/node/v24.22.2/LICENSE",
        "5888dbb9a1d2b18f2c3e6c5f6af1b39de658372b402a0577b002777f14c62ace",
    ),
    (
        "BusyBox-Debian.txt",
        "https://metadata.ftp-master.debian.org/changelogs/main/b/busybox/busybox_1.37.0-6_copyright",
        "336d995e819d3a7a3fdbf3f5041c07094f75ee849acb3bb742b7503d45786329",
    ),
    (
        "GCC-Debian.txt",
        "https://metadata.ftp-master.debian.org/changelogs/main/g/gcc-14/gcc-14_14.2.0-19_copyright",
        "20390f8a6f3b1e4d7cb45dd8652dabb259bbef688cbad839bcdb0b9ba7252f79",
    ),
    (
        "GPL2.txt",
        "https://raw.githubusercontent.com/torvalds/linux/v6.12/LICENSES/preferred/GPL-2.0",
        "f6b78c087c3ebdf0f3c13415070dd480a3f35d8fc76f3d02180a407c1c812f79",
    ),
    (
        "GCCRuntime.txt",
        "https://raw.githubusercontent.com/gcc-mirror/gcc/releases/gcc-14.2.0/COPYING.RUNTIME",
        "9d6b43ce4d8de0c878bf16b54d8e7a10d9bd42b75178153e3af6a815bdc90f74",
    ),
    (
        "GPL3.txt",
        "https://raw.githubusercontent.com/gcc-mirror/gcc/releases/gcc-14.2.0/COPYING3",
        "8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903",
    ),
    (
        "Linux-COPYING.txt",
        "https://raw.githubusercontent.com/torvalds/linux/v6.12/COPYING",
        "fb5a425bd3b3cd6071a3a9aff9909a859e7c1158d54d32e07658398cd67eb6a0",
    ),
    (
        "Linux-syscall-note.txt",
        "https://raw.githubusercontent.com/torvalds/linux/v6.12/LICENSES/exceptions/Linux-syscall-note",
        "8e378ab93586eb55135d3bc119cce787f7324f48394777d00c34fa3d0be3303f",
    ),
    (
        "glibc.txt",
        "https://raw.githubusercontent.com/bminor/glibc/glibc-2.41/COPYING.LIB",
        "dc626520dcd53a22f727af3ee42c770e56c97a64fe3adb063799d8ab032fe551",
    ),
]


def guest_notices(output, destination=None):
    cache = output / "guest-notices"
    if destination is None:
        cache.mkdir(exist_ok=True)
    for name, url, pin in GUEST_NOTICES:
        if destination is None:
            data = subprocess.check_output(
                ["curl", "-q", "-fsSL", "--proto", "=https", "--retry", "2", "--max-time", "60", url]
            )
        else:
            data = (cache / name).read_bytes()
        if hashlib.sha256(data).hexdigest() != pin:
            raise ValueError(f"Unexpected {name} notice. Run the guest preparation step again.")
        ((destination or cache) / name).write_bytes(data)


def guest_components(source, dest, node, *, vsock=False):
    """Keep Node separate so a word count or notebook never loads it."""
    if digest(source) != "8fb4b1911dc26a529ada5780e94320d70e6066d3adcdd938c2d744322fe90b64":
        raise ValueError("Choose the matching ARM64 initrd.gz for this version of Cloak.")
    wanted = {
        "usr/bin/busybox",
        "usr/lib/modules/virtio-rng.ko",
        "usr/local/bin/node",
        "usr/lib/ld-linux-aarch64.so.1",
        "usr/lib/aarch64-linux-gnu/libc.so.6",
        "usr/lib/aarch64-linux-gnu/libdl.so.2",
        "usr/lib/aarch64-linux-gnu/libgcc_s.so.1",
        "usr/lib/aarch64-linux-gnu/libm.so.6",
        "usr/lib/aarch64-linux-gnu/libpthread.so.0",
        "usr/lib/aarch64-linux-gnu/libstdc++.so.6",
        "TRAILER!!!",
    }
    if vsock:
        wanted.update(f"usr/lib/modules/{name}.ko" for name in (
            "vsock", "vmw_vsock_virtio_transport_common", "vmw_vsock_virtio_transport"
        ))
    with gzip.open(source, "rb") as src, dest.open("wb") as out, node.open("wb") as js:
        while wanted:
            header = src.read(110)
            size = int(header[54:62], 16)
            n = int(header[94:102], 16)
            name = src.read(n + (-(110 + n) % 4))
            key = name[: n - 1].decode().removeprefix("./")
            padding = -size % 4
            if key not in wanted:
                src.seek(size + padding, os.SEEK_CUR)
                continue
            wanted.remove(key)
            if key == "usr/local/bin/node":
                target = js
            else:
                target = out
                out.write(header)
                out.write(name)
                size += padding
            while size:
                data = src.read(min(size, 1 << 20))
                if not data:
                    raise ValueError("Incomplete Linux pack")
                target.write(data)
                size -= len(data)
            if target is js:
                src.seek(padding, os.SEEK_CUR)


def guest_pack(options, work):
    # The ARM64 guest is identical on Linux x64, Linux ARM64 and Windows x64.
    project = ROOT / "desktop-checks/guest"
    go = dict(
        os.environ, GOTOOLCHAIN="local", GOWORK="off", CGO_ENABLED="0", GOOS="linux", GOARCH="arm64"
    )
    if options.prepare:
        subprocess.run(["go", "mod", "download"], cwd=project, env=go, check=True)
        guest_notices(options.output)
        return
    go["GOPROXY"] = "off"
    folder = work / "guest"
    folder.mkdir()
    guest_components(options.guest_pack / "initrd.gz", folder / "components.cpio", folder / "node-arm64")
    for name in ["Image", "cloak-notebook-arm64.cpio"]:
        shutil.copyfile(options.guest_pack / name, folder / name)
    subprocess.run(
        [
            "go", "build", "-tags=cloakqemu", "-trimpath", "-mod=readonly",
            "-buildvcs=false", "-ldflags=-s -w -buildid=",
            "-o", folder / "cloak-check-qemu-arm64", ".",
        ],
        cwd=project,
        env=go,
        check=True,
    )
    # The desktop verifies the files required for each recipe against its own pins.
    entries = [f"{digest(file)}  {file.name}" for file in sorted(folder.iterdir())]
    (folder / "SHA256SUMS").write_text("\n".join(entries) + "\n", encoding="utf-8", newline="\n")
    docs = folder / "notices"
    docs.mkdir()
    guest_notices(options.output, docs)
    for source in [ROOT / "LICENSE", ROOT / "THIRD_PARTY_NOTICES.md", project.parent / "notebook-requirements.txt"]:
        shutil.copyfile(source, docs / source.name)
    for name, args in [
        ("Go", ["env", "GOROOT"]),
        ("Go sys", ["list", "-mod=readonly", "-m", "-f", "{{.Dir}}", "golang.org/x/sys"]),
    ]:
        path = subprocess.check_output(["go", *args], cwd=project, env=go, text=True).strip()
        shutil.copyfile(Path(path) / "LICENSE", docs / f"{name}.txt")
    shutil.copyfile(HERE / "linux/Guest.md", folder / "README.md")
    windows = TARGETS[options.target][0] == "windows"
    name = "cloak-dev-t-guest-arm64" + (".zip" if windows else ".tar.gz")
    archive(folder, work / name, windows)
    output = options.output / name
    (work / name).replace(output)
    print(f"{digest(output)}  {output}")


def build(options, work):
    target = options.target
    system, arch = TARGETS[target]
    windows = system == "windows"
    suffix = ".exe" if windows else ""
    version = tomllib.loads((ROOT / "desktop-gpui/Cargo.toml").read_text())["package"]["version"]
    name = f"cloak-dev-t-{version}-{target}"
    folder = work / name
    bin_dir = folder / "bin"
    bin_dir.mkdir(parents=True)
    target_dir = Path(os.getenv("CARGO_TARGET_DIR", options.output / "target")).resolve()
    packages = {}
    for project, relative in PROGRAMS.items():
        root = ROOT / project
        toolchain = tomllib.loads((root / "rust-toolchain.toml").read_text())["toolchain"][
            "channel"
        ]
        cargo = ["cargo", "+" + toolchain]
        executable = Path(relative).name
        if options.prepare:
            subprocess.run(cargo + ["fetch", "--locked", "--target", target], cwd=root, check=True)
            continue
        app = windows and project == "desktop-gpui"
        command = cargo + [
            "rustc" if app else "build",
            "--frozen",
            "--release",
            "--target",
            target,
            "--target-dir",
            target_dir,
            "--bin",
            executable,
        ]
        if app:
            command += resources(work, version)
        subprocess.run(command, cwd=root, env=compiler_environment(target, target_dir), check=True)
        dest = bin_dir / (relative + suffix)
        dest.parent.mkdir(exist_ok=True)
        shutil.copyfile(target_dir / target / "release" / dest.name, dest)
        dest.chmod(0o755)
        meta = cargo + ["metadata", "--frozen", "--format-version=1", "--filter-platform", target]
        packages.update(dependencies(json.loads(subprocess.check_output(meta, cwd=root))))

    go = dict(
        os.environ, GOTOOLCHAIN="local", GOWORK="off", CGO_ENABLED="0", GOOS=system, GOARCH=arch
    )
    if options.prepare:
        subprocess.run(["go", "mod", "download"], cwd=ROOT / "handoff", env=go, check=True)
        return
    (bin_dir / "handoff").mkdir()
    handoff = bin_dir / "handoff" / ("cloak-handoff" + suffix)
    subprocess.run(
        [
            "go",
            "build",
            "-trimpath",
            "-mod=readonly",
            "-buildvcs=false",
            "-ldflags=-s -w",
            "-o",
            handoff,
            ".",
        ],
        cwd=ROOT / "handoff",
        env=dict(go, GOPROXY="off"),
        check=True,
    )
    handoff.chmod(0o755)
    if options.runtimes:
        runtimes(options.runtimes, bin_dir, suffix)
    pins = [
        {"path": file.relative_to(bin_dir).as_posix(), "sha256": digest(file)}
        for file in sorted(bin_dir.rglob("*"))
        if file.is_file()
    ]
    manifest = {"app": "sh.regents.cloak.dev.t", "target": target, "version": version, "pins": pins}
    (bin_dir / "manifest.json").write_text(
        json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    for file in ["LICENSE", "THIRD_PARTY_NOTICES.md"]:
        shutil.copyfile(ROOT / file, folder / file)
    notices(folder / "notices", packages, go)
    system_dir = HERE / system
    shutil.copyfile(system_dir / "README.md", folder / "README.md")
    if windows:
        for file in ["Cloak Dev T.cmd", "Register.ps1"]:
            content = (system_dir / file).read_text(encoding="utf-8")
            (folder / file).write_text(content, encoding="utf-8", newline="\r\n")
    else:
        shutil.copyfile(ICONS / "128x128@2x.png", folder / "Cloak.png")
        for file in ["AppRun", "register"]:
            shutil.copyfile(system_dir / file, folder / file)
            (folder / file).chmod(0o755)
    output = options.output / (name + (".zip" if windows else ".tar.gz"))
    partial = work / output.name
    archive(folder, partial, windows)
    partial.replace(output)
    print(f"{digest(output)}  {output}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=TARGETS, default=native_target())
    parser.add_argument(
        "--output", type=Path, required=True, help="Directory for build products and archive"
    )
    parser.add_argument(
        "--prepare", action="store_true", help="Fetch locked dependencies, then stop"
    )
    parser.add_argument(
        "--runtimes", type=Path, help="Optional directory of target-specific runtime files"
    )
    parser.add_argument(
        "--guest-pack", type=Path, help="Build the optional guest separately from local ARM64 inputs"
    )
    args = parser.parse_args()
    if args.target not in TARGETS:
        parser.error("Choose a supported target and run on a machine with its native build tools.")
    args.output = args.output.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    os.environ["RUSTUP_AUTO_INSTALL"] = "0"
    with tempfile.TemporaryDirectory(dir=args.output) as temp:
        try:
            if args.guest_pack:
                guest_pack(args, Path(temp))
            else:
                build(args, Path(temp))
        except subprocess.CalledProcessError as error:
            sys.exit(error.returncode)
        except (OSError, ValueError) as error:
            sys.exit(str(error))
