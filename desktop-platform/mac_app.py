"""Assemble a local Apple silicon build from locked sources and staged public runtime files."""
import argparse
import json
import os
import plistlib
import shutil
import subprocess as sp
import tempfile
import tomllib
from pathlib import Path

from package import HERE, PROGRAMS, ROOT, dependencies, digest, guest_components, guest_notices, notices

NAME = "Cloak Dev T"
APP_ID = "sh.regents.cloak.dev.t"
TARGET = "aarch64-apple-darwin"


def run(*command, **options):
    sp.run(command, check=True, **options)


def sign(file, identifier, entitlements=None):
    options = ["--entitlements", entitlements] if entitlements else []
    run("codesign", "--force", "--sign", "-", "--identifier", APP_ID + identifier, *options, file)


def bundle(output, source, work):
    app = work / (NAME + ".app")
    contents = app / "Contents"
    mac = contents / "MacOS"
    assets = contents / "Resources"
    guest = assets / "guest"
    worker = assets / "worker"
    for directory in [mac, guest, worker, assets / "handoff", assets / "tor"]:
        directory.mkdir(parents=True)

    platform = HERE / "macos"
    checks = ROOT / "desktop-checks"
    with (platform / "Info.plist").open("rb") as stream:
        info = plistlib.load(stream)
    version = tomllib.loads((ROOT / "desktop-gpui/Cargo.toml").read_text())["package"]["version"]
    info.update(
        CFBundleIdentifier=APP_ID, CFBundleExecutable="cloak-desktop", CFBundleDisplayName=NAME,
        CFBundlePackageType="APPL", CFBundleIconFile="AppIcon.icns", CFBundleInfoDictionaryVersion="6.0",
        CFBundleVersion=version, CFBundleShortVersionString=version, LSMinimumSystemVersion="26.0",
        NSHighResolutionCapable=True, NSPrincipalClass="NSApplication",
        CFBundleURLTypes=[dict(CFBundleURLName=APP_ID, CFBundleURLSchemes=["cloak-dev-t"])],
        CFBundleDocumentTypes=[dict(CFBundleTypeName="Cloak document", CFBundleTypeRole="Viewer",
            LSHandlerRank="Alternate", LSItemContentTypes=[
                "public.plain-text", "public.comma-separated-values-text", "public.rtf",
                "com.adobe.pdf", "org.openxmlformats.wordprocessingml.document",
                "org.oasis-open.opendocument.text", "public.image", "public.audio", "public.movie"
            ])],
    )
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    shutil.copyfile(ROOT / "app/AppIcon.icns", assets / "AppIcon.icns")

    packages = {}
    target = Path(os.getenv("CARGO_TARGET_DIR", output / "target")).resolve()
    env = dict(os.environ, LZMA_API_STATIC="1", RUSTUP_AUTO_INSTALL="0", CARGO_TARGET_DIR=str(target))
    cargo = ["cargo", "+1.100.1"]
    for project, name in PROGRAMS.items():
        folder = ROOT / project
        dest = (assets if "/" in name else mac) / name
        dest.parent.mkdir(exist_ok=True)
        run(*cargo, "build", "--frozen", "--release", "-j", "3", "--bin", dest.name, cwd=folder, env=env)
        shutil.copy(target / "release" / dest.name, dest)
        metadata = sp.check_output(cargo + ["metadata", "--frozen", "--format-version=1", "--filter-platform", TARGET], cwd=folder, env=env)
        packages.update(dependencies(json.loads(metadata)))

    swift = ["lockf", "-k", "/tmp/cloak-build.lock", "xcrun", "swiftc", "-O", "-swift-version", "6",
             "-parse-as-library", "-target", "arm64-apple-macosx26.0"]
    run(*swift, *sorted(platform.glob("*.swift")), "-Xlinker", "-sectcreate", "-Xlinker", "__TEXT",
        "-Xlinker", "__info_plist", "-Xlinker", platform / "Info.plist", "-o", mac / "cloak-platform")
    run(*swift, checks / "CheckHost.swift", "-o", mac / "cloak-check-host")
    go = dict(os.environ, GOTOOLCHAIN="local", GOWORK="off", CGO_ENABLED="0", GOPROXY="off", GOARCH="arm64")
    for system, project, destination in [
        ("darwin", ROOT / "handoff", assets / "handoff/cloak-handoff"),
        ("linux", checks / "guest", guest / "cloak-check-linux-arm64"),
    ]:
        run("go", "build", "-trimpath", "-mod=readonly", "-buildvcs=false", "-ldflags=-s -w -buildid=",
            "-o", destination, ".", cwd=project, env=dict(go, GOOS=system))

    guest_components(source / "initrd.gz", guest / "components.cpio", guest / "node-arm64", vsock=True)
    for name in ["Image", "cloak-notebook-arm64.cpio"]:
        shutil.copyfile(source / name, guest / name)
    for name in ["nano", "inkling-safe.json", "cloak-devt-llama", "cloak-devt-nano", "cloak-devt-vmlx"]:
        shutil.copy(source / name, worker / name)
    for name in ["Info.plist", "Resources/default.metallib"]:
        part = Path("mlx-swift_Cmlx.bundle/Contents") / name
        (worker / part).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / part, worker / part)
    for name in ["tor/tor", "tor/libevent-2.1.7.dylib", "cloak-voice-base.bin"]:
        shutil.copy(source / name, assets / name)
    shutil.copy(source / "cloak-transcribe", mac / "cloak-transcribe")
    for name in ["agent", "transcribe", "platform"]:
        sign(mac / ("cloak-" + name), "." + name)
    sign(mac / "cloak-check-host", ".check", checks / "CheckHost.entitlements")

    docs = assets / "notices"
    notices(docs, packages, go)
    guest_notices(source, docs)
    for file in [ROOT / "LICENSE", ROOT / "THIRD_PARTY_NOTICES.md", checks / "notebook-requirements.txt",
                 source / "LICENSE-whisper.cpp", *sorted((HERE / "voice").glob("LICENSE-*"))]:
        shutil.copyfile(file, docs / file.name)
    pins = [{"part": p.name, "path": p.relative_to(assets).as_posix(), "sha256": digest(p)}
            for p in sorted(assets.rglob("*")) if p.is_file() and docs not in p.parents]
    manifest = dict(app=APP_ID, target=TARGET, version=version, pins=pins)
    (assets / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    sign(app, "")
    path = work / "Cloak-Dev-T-Mac-arm64.zip"
    run("ditto", "-c", "-k", "--keepParent", "--norsrc", app, path)
    final = output / path.name
    path.replace(final)
    print(digest(final), final)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--runtimes", type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output.resolve()) as scratch:
        bundle(args.output.resolve(), args.runtimes.resolve(), Path(scratch))
