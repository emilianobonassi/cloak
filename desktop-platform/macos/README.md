# Cloak Dev T for Apple silicon

This command makes a local, ad hoc signed app for macOS 26 or later. It uses the separate `sh.regents.cloak.dev.t` identity, the `cloak-dev-t` link scheme and its own data directory. It does not install the app, register a login item, use a developer certificate, upload anything or change a release feed.

## Build inputs

Use an Apple silicon Mac with the macOS 26 SDK, Swift 6, Go 1.26.1, Rust 1.100.1, Python 3.11 or later, and the dependencies in each project's lockfile. Run the commands from the checkout root. Keep the staging folder outside your personal Cloak data. Build with GPUI Kit 1.0.0.

Stage the following public inputs in a single folder, referred to here as `$RUNTIMES`.

- Copy the ARM64 `Image` and `initrd.gz` from the matching Cloak Linux runtime. Follow the [guest instructions](../linux/Guest.md) to build `cloak-notebook-arm64.cpio` and fetch the license files under `guest-notices/`. The Mac packager extracts only the required files. It adds the virtual socket drivers for Apple Virtualization. It builds the service directly from `desktop-checks/guest`.
- Stage the native Mac `cloak-transcribe` binary, `cloak-voice-base.bin` and `LICENSE-whisper.cpp`. Use the [voice sources and pinned multilingual base model](../voice/README.md). The executable takes Whisper CLI arguments, reads a WAV from standard input and writes timestamped text. The Mac executable must be built with its native libraries included.
- Copy the Apple silicon Tor and libevent binaries into `tor/tor` and `tor/libevent-2.1.7.dylib` from the reviewed runtime. Keep their signatures. Copy the signed `nano` runtime beside the worker executables. Leave personal keys, prompts, chat models, wallets and account files out of this folder.
- Build the three model workers. Set `VENDOR` to an absolute checkout path containing the matching `reference/src/llama.cpp` and built `llama-worker/.llama/lib`. Set `RUNTIMES` to an absolute staging path. The builds use the local sandbox entitlements, preset and Metal resources. SwiftPM may fetch locked dependencies when its cache is empty.

```sh
for engine in llama nano vmlx
do
  sh desktop-gpui/mac/build-model-worker.sh "$RUNTIMES" "$VENDOR" "$engine"
done
```

## Assemble the app

After the dependencies are cached, the packaging command builds the four Rust executables, the two Swift host tools, the Go handoff program and Linux helper offline. It reads the staged files by name and writes a new local archive. The same inputs are needed each time. Use a separate output folder to keep an older archive.

```sh
python3 -B desktop-platform/mac_app.py --runtimes "$RUNTIMES" --output "$OUT"
```

Use Archive Utility or `ditto -x -k` to extract `Cloak-Dev-T-Mac-arm64.zip`. Keep the contents of the app together. Open the app from a local folder. An existing shared model may appear in the model list. The app includes inference runtimes and speech weights. It does not ship chat weights.

## Try it locally

Start at **Get started**. In **Local → Notebooks**, make a copy of **Workshop budget**, run it and inspect the $216 remainder. In **Local → Voice Notes**, choose **Try sample**. Save the transcript, open **Ask in Chat** and read the attached text before sending a question to an installed local model. Click the numbered source in the response. Quit and reopen. The saved transcript and notebook should remain. A temporary chat should be gone.

For a separate disposable profile, pass a new path under a temporary directory to the executable. Keep the environment settings scoped to the launched process.

```sh
scratch=$(mktemp -d)
TMPDIR="$scratch" CLOAK_DEV_NO_KEYCHAIN=1 \
  "$APP/Contents/MacOS/cloak-desktop" --data-dir "$scratch/preview"
```

Set `APP` to the extracted app's full path. Keep using the same scratch directory to check a restart. A disposable profile is for sample data. The Mac model workers read the Dev T model library and the shared Cloak model library. They cannot run weights from a separate scratch folder, even if file verification succeeds there. For local chat, launch the app normally and choose Local → Models → Details → Import files to copy the model into the Dev T library. The shared library stays read-only.
