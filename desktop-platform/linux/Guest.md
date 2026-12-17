# Linux guest for Cloak Dev T

The optional guest runs project checks and marimo notebooks. Close Cloak. Extract the archive into the app’s `bin` directory so that `bin/guest/Image` exists. Keep the five files listed in `guest/SHA256SUMS` together. Reopen Cloak.

* On Linux, use your distribution’s `qemu-system-aarch64` with seccomp support and `bwrap` in `/usr/bin`. Debian provides these in `qemu-system-arm` and `bubblewrap`. Local policy must allow bubblewrap to create private user, network and process namespaces.
* On Windows 11 x64, use a local [QEMU installation](https://www.qemu.org/download/#windows) with `%ProgramFiles%\qemu\qemu-system-aarch64.exe`. The app starts it under a dedicated Windows AppContainer with no network capability. This experimental path still needs verification on a Windows desktop.

Each approved run starts a fresh 768 MiB ARM64 guest using [QEMU software emulation](https://www.qemu.org/docs/master/system/arm/virt.html). Hardware virtualization is unnecessary. The app verifies the kernel, boot components, check service and any required Node or Python layer against its built-in checksums. The guest receives only the selected snapshot over a private channel. It has no shared folders, disks or network card. The host closes the guest before recording a result. Cloak leaves execution unavailable if the local isolation tools fail.

## Build this optional pack

Use Go 1.26.1 for the pinned service and curl to fetch the component notices. Stage the public ARM64 `Image` and `initrd.gz` in `out/guest-input`. The first command below builds the notebook layer with Python and uv. It and the second command need public dependency downloads. Keep the notices in `out/guest-notices`. With those files, the inputs and Go modules cached, the third command runs offline. Use the host’s Python command from a checkout.

```sh
python3 desktop-checks/notebook-pack.py out/guest-input/cloak-notebook-arm64.cpio
python3 desktop-platform/package.py --output out --guest-pack out/guest-input --prepare
python3 desktop-platform/package.py --output out --guest-pack out/guest-input
```

For a ZIP, add `--target x86_64-pc-windows-msvc`. For a Linux tarball, use `--target aarch64-unknown-linux-gnu` or `--target x86_64-unknown-linux-gnu`. Only the container format changes. The package leaves out the original root filesystem and its services. The host supplies QEMU and its operating system sandbox.

## Component sources

* The Cloak checkout contains `guest/image/Dockerfile` and `guest/image/build-initramfs.sh`. They describe the ARM image from [Debian trixie, 28 October 2026](https://snapshot.debian.org/archive/debian/20261028T000000Z/). The Linux 6.12.107+deb13-arm64 kernel and virtio RNG module come from [Linux](https://sources.debian.org/src/linux/), and [BusyBox 1.37.0](https://sources.debian.org/src/busybox/) supplies file tools. Both use GPL version 2. The loader and runtime libraries come from [glibc 2.41-12+deb13u4](https://snapshot.debian.org/package/glibc/2.41-12%2Bdeb13u4/) and [GCC 14.2.0-19](https://snapshot.debian.org/package/gcc-14/14.2.0-19/). See the source packages for copyright notices, LGPL terms and the GCC runtime exception.
* [Node.js 24.22.2](https://github.com/nodejs/node/tree/v24.22.2) includes OpenJS Foundation and contributor code. See its [license and dependency notices](https://github.com/nodejs/node/blob/v24.22.2/LICENSE).
* The Python layer uses [CPython 3.12.15](https://github.com/python/cpython/tree/v3.12.15) from [Astral’s standalone build](https://github.com/astral-sh/python-build-standalone/releases/tag/20261013), [marimo 0.26.1](https://github.com/marimo-team/marimo/tree/0.26.1) and the pinned packages in `notices/notebook-requirements.txt`. See `desktop-checks/notebook-pack.py` for exact inputs. The notebook archive includes `python/lib/python3.12/LICENSE.txt` and wheel license files in package metadata.
* The single-use check service comes from `desktop-checks/guest`. It uses [Go](https://go.dev/) and [golang.org/x/sys](https://pkg.go.dev/golang.org/x/sys@v0.45.0). See `notices` for Go, x/sys, Cloak and the other runtime notices.
