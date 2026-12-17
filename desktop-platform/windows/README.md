# Cloak Dev T for Windows

Extract the whole ZIP on a Windows 11 x64 PC. Double-click `Cloak Dev T.cmd` or open `bin\cloak-desktop.exe` directly. Keep the folder together. The launcher needs no installer, browser or network. The native app uses Direct3D 11.

To add a Start shortcut and open `cloak-dev-t` links for your account, run the first command in PowerShell from the extracted folder. Register again if you move the folder. If local policy prevents running scripts, the executable still opens directly.

```powershell
.\Register.ps1
.\bin\cloak-desktop.exe cloak-dev-t://local/models
.\bin\cloak-desktop.exe cloak-dev-t://help
```

## Project checks and notebooks

The optional Linux guest needs `%ProgramFiles%\qemu\qemu-system-aarch64.exe` and Windows AppContainer support. Extract the separate guest ZIP into `bin` so that `bin\guest\Image` exists. See `desktop-platform/linux/Guest.md` in the checkout for the separate build. Windows guest execution remains experimental pending verification on Windows hardware.

## Quick access and login

In **Settings → General**, turn on **Show in notification area** to keep Cloak available after its last window closes. Look in the taskbar overflow menu if Windows hides the icon. The optional keyboard shortcuts use Windows [registered hotkeys](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey). If a key is unavailable, choose another or use Ctrl+Shift+K with Cloak in front.

After registering this copy, turn on **Open at login** to add a shortcut to your Startup folder. This opens a regular Cloak window when you sign in. The setting starts off. Windows Startup Apps or organization policy can prevent a shortcut from running. Turn it off before moving the folder.

To remove this copy's Start shortcut, link handler and matching login shortcut, run `.\Register.ps1 -Remove` before deleting the extracted folder. Registration leaves other Cloak versions alone. Workspace data stays in `%LOCALAPPDATA%\Regents\Cloak Dev T\data\workspace-v1`.

## Building from a checkout

Use an x64 Visual Studio Developer PowerShell with C++ build tools, Windows SDK (`rc.exe` and `fxc.exe`), CMake, Git, Python 3.11+, Go 1.24+ and rustup with MSVC toolchains 1.100.1 and 1.97.1. The SDK compiles the GPUI shaders and embeds the app icon and display settings.

From the repository root, use the first command while online to cache locked dependencies. The second runs offline and prints the ZIP path and SHA-256 digest.

```powershell
python desktop-platform/package.py --output out --prepare
python desktop-platform/package.py --output out
```

The unsigned archive includes the GPUI app, project assistant, NEAR and Sender helpers, phone handoff and notices. The guide, logos and catalogs are embedded in the executable. The base archive omits chat models, the Apple media helper and the Mac virtual machine. The optional voice pack includes its own speech recognition model.

For an offline model engine, supply `--runtimes <directory>` during packaging. Stage the desired Windows files under that directory before building.

* `llama-runtime\llama-server.exe` with its DLLs and optional `vulkan\` plugin supports GGUF inference. Import compatible model weights separately.
* `tor\tor.exe` with its DLLs enables the optional Tor route.
* `cloak-transcribe.exe` with `cloak-voice-base.bin` transcribes WAV, FLAC and MP3 imports. The optional voice build is documented in `desktop-platform/voice/README.md` in the checkout.

Keep runtime license files beside their binaries. To include the repository's pinned server and Tor, run these commands from a developer shell. The first two download the runtimes. Packaging then works offline.

```powershell
python windows/scripts/stage-llama.py out/runtimes/llama-runtime
python windows/scripts/stage-tor.py out/runtimes/tor
python desktop-platform/package.py --output out --runtimes out/runtimes
```
