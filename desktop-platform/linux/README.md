# Cloak Dev T for Linux

Extract the whole archive and open `AppRun`. Keep the folder together. Launching requires no installer, browser or network. Use a Wayland desktop with Vulkan, or an X11 desktop with Vulkan or OpenGL ES. The app links to XCB, xkbcommon, xkbcommon-x11 and liblzma. The project assistant also needs bubblewrap and permission to start its sandbox.

To keep saved work across restarts, use a desktop session with an unlocked default keyring and a running Secret Service. The verified Debian setup used GNOME Keyring, `secret-tool` from `libsecret-tools` and `gdbus` from `libglib2.0-bin`. If Cloak says a change hasn’t been saved, leave that window open. Restore the desktop service and its two command-line tools, choose **Retry**, and check that the warning clears before quitting.

If an older software Vulkan driver shows a blank window on X11, quit the app and try `env -u WAYLAND_DISPLAY VK_ICD_FILENAMES=/dev/null LIBGL_ALWAYS_SOFTWARE=1 ./AppRun` in a terminal. This uses an X11 display and Mesa's software OpenGL ES driver for that session. GPU acceleration can also be unavailable to helpers launched from it.

To add this copy to your app menu, run `./register` from the extracted folder. Run it again after moving the folder. The [desktop entry](https://specifications.freedesktop.org/desktop-entry/latest/exec-variables.html) advertises only `cloak-dev-t` links and adds quick actions for local models, work and help. It leaves existing [default application choices](https://specifications.freedesktop.org/mime-apps-spec/latest/default.html) alone. Installations with `desktop-file-utils` refresh the list of link handlers immediately.

```sh
./AppRun cloak-dev-t://local/models
./AppRun cloak-dev-t://help
```

## Open local files

Drop one or more files onto the installed app icon, or pass them to `AppRun`. Cloak lists the items for review. Choose how to use each item in the app. Use `--` before filenames starting with a dash.

```sh
./AppRun "Project notes.md" "Résumé.pdf"
./AppRun file:///home/you/Documents/Reading%20list.txt
./AppRun -- "-draft.md" "research.csv"
```

Run `./register --files` to offer Cloak in **Open With** for text documents, notebooks, PDFs, Word, OpenDocument, RTF, subtitles and tables. A copy with the voice pack also offers WAV, FLAC and MP3. The launcher advertises these types without editing your default-app preferences. If you have no preferred app for a type, your desktop may choose Cloak. Run `./register` again to stop advertising file types while keeping the menu and links.

## Project checks and notebooks

Extract the separate Linux guest archive into `bin` so that `bin/guest/Image` exists. The app needs `/usr/bin/qemu-system-aarch64` with seccomp support and `/usr/bin/bwrap` with permission to create isolated user and network namespaces. On Debian the packages are `qemu-system-arm` and `bubblewrap`. This works through software emulation on ARM64 and x86-64. See `desktop-platform/linux/Guest.md` in the checkout for the separate build.

## Quick access and login

In **Settings → General**, turn on **Show in system tray** to keep Cloak available when its last window closes. The menu uses your desktop’s StatusNotifierItem host. If that host stops and no desktop shortcut is available, Cloak reopens Settings. The two optional system shortcuts use the [desktop shortcut portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html). Confirm your preferred keys in the system dialog. Ctrl+Shift+K opens Quick Bar inside Cloak even without a portal.

After registering this copy, turn on **Open at login** to open a regular Cloak window at sign-in. This adds an [autostart entry](https://specifications.freedesktop.org/autostart/latest/) for your user account. It starts off. Turn it off before moving the folder.

Use `./register --remove` before deleting the extracted folder. It removes this copy’s menu, protocol and unchanged login entries. Your workspace stays in `$XDG_DATA_HOME/cloakdevt/workspace-v1` or `~/.local/share/cloakdevt/workspace-v1`.

## Building from a checkout

Use Python 3.11+, rustup with Rust 1.100.1 and 1.97.1, Go 1.24+, Git, a C/C++ toolchain, CMake and pkg-config. On Debian, build dependencies include `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libxcb1-dev`, `libwayland-dev`, `libfontconfig-dev`, `libfreetype-dev` and `liblzma-dev`. Build on the oldest Linux distribution you intend to support, such as Debian 12. Optional runtimes can require newer system libraries. Match the build machine to the intended CPU, x86-64 or ARM64.

From the repository root, use the first command while online to cache locked dependencies. The second builds from the cache and prints the archive path and SHA-256 digest.

```sh
python3 desktop-platform/package.py --output out --prepare
python3 desktop-platform/package.py --output out
```

The archive includes the GPUI app, project assistant, NEAR and Sender helpers, phone handoff and notices. The guide, logos and catalogs are embedded in the executable. The base archive omits chat models, the Apple media helper and the Mac virtual machine. The optional voice pack includes its own speech recognition model.

For an offline model engine, supply `--runtimes <directory>` during packaging. Stage the desired Linux files under that directory before building.

* `llama-runtime/llama-server` with its shared libraries and optional `vulkan/` plugin supports GGUF inference. Import compatible model weights separately. Both pinned CPU runtimes need OpenSSL 3 and libgomp. For x86-64, use glibc 2.34+ and a libstdc++ with GLIBCXX_3.4.30. ARM64 needs glibc 2.38+ and GLIBCXX_3.4.32.
* `tor/tor` with its shared libraries enables the optional Tor route.
* `cloak-transcribe` with `cloak-voice-base.bin` transcribes WAV, FLAC and MP3 imports. The optional voice build is documented in `desktop-platform/voice/README.md` in the checkout.

Keep runtime license files beside their binaries. To include the repository's pinned CPU server and Tor, run these commands on the target Linux architecture. The first two download the runtimes. Packaging then works offline.

```sh
python3 scripts/linux/stage-llama.py out/runtimes/llama-runtime --backend cpu
python3 scripts/linux/stage-tor.py out/runtimes/tor
python3 desktop-platform/package.py --output out --runtimes out/runtimes
```
