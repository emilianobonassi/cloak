//! One offline guest per run. QEMU receives only the two boot files and
//! communicates over a dedicated serial port. Host isolation is mandatory.
#[cfg(windows)]
use super::Child;
#[cfg(target_os = "linux")]
use super::Command;
use anyhow::{Context as _, Result, bail};
use std::path::Path;

const START: &str = "Linux couldn’t start. Check the QEMU installation and host isolation support.";

// No disks, display, network, shared directories or monitor. The kernel console
// goes to a null device so its messages cannot share the result stream.
fn arguments() -> Vec<String> {
    let (kernel, initrd) = if cfg!(windows) {
        ("Image", "initrd")
    } else {
        ("/guest/Image", "/guest/initrd")
    };
    [
        "-nodefaults",
        "-no-user-config",
        "-machine",
        "virt",
        "-accel",
        "tcg",
        "-cpu",
        "max",
        "-smp",
        "2",
        "-m",
        "768M",
        "-nic",
        "none",
        "-display",
        "none",
        "-monitor",
        "none",
        "-serial",
        "null",
        "-parallel",
        "none",
        "-no-reboot",
        "-object",
        "rng-builtin,id=entropy",
        "-device",
        "virtio-serial-pci,id=checker",
        "-device",
        "virtio-rng-pci,rng=entropy",
        "-chardev",
        "stdio,id=channel,mux=off,signal=off",
        "-device",
        "virtserialport,bus=checker.0,nr=1,chardev=channel,name=sh.regents.cloak.check",
        "-kernel",
        kernel,
        "-initrd",
        initrd,
        "-append",
        "console=ttyAMA0 rdinit=/init quiet panic=1",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

#[cfg(target_os = "linux")]
pub(super) fn command(folder: &Path) -> Result<Command> {
    use cloak_core::linux_sandbox::{LinuxSandboxPolicy, build_bwrap_args};
    let qemu = Path::new("/usr/bin/qemu-system-aarch64");
    if !qemu.is_file() {
        bail!("Install your distribution’s ARM system emulator (qemu-system-arm) to run isolated Linux.");
    }
    let mut policy = LinuxSandboxPolicy::zero_egress_worker(qemu, Vec::new(), folder);
    policy.read_write_paths.clear();
    let mut args = arguments();
    args.extend([
        "-sandbox".into(),
        "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny".into(),
    ]);
    let mut wrapped = build_bwrap_args(&policy, qemu, &args)?;
    // Keep host paths and library overrides out of the emulator.
    let split = wrapped.iter().rposition(|a| a == "--").context(START)?;
    wrapped.splice(
        split..split,
        ["--clearenv", "--ro-bind", folder.to_str().context(START)?, "/guest"].map(str::to_owned),
    );
    let mut command = Command::new("/usr/bin/bwrap");
    command.current_dir("/").args(wrapped);
    Ok(command)
}

#[cfg(windows)]
pub(super) async fn launch(folder: &Path) -> Result<Child> {
    use cloak_win_sandbox::{
        AppContainerProfileId, AppContainerSpawnSpec, NetworkCapabilityPolicy, StdioPolicy, spawn_in_appcontainer,
    };
    let executable = std::path::PathBuf::from(std::env::var_os("ProgramFiles").context(START)?)
        .join("qemu")
        .join("qemu-system-aarch64.exe");
    if !executable.is_file() {
        bail!("Install QEMU with ARM system emulation in Program Files\\qemu to run isolated Linux.");
    }
    let spec = AppContainerSpawnSpec {
        profile: AppContainerProfileId::DesktopGuest,
        network: NetworkCapabilityPolicy::ZeroNetwork,
        stdio: StdioPolicy::PipedStdioNullStderr,
        executable,
        args: arguments().into_iter().map(Into::into).collect(),
        working_dir: folder.to_owned(),
        env: Vec::new(),
        readonly_dirs: vec![folder.to_owned()],
        readwrite_dirs: Vec::new(),
        max_active_processes: Some(1),
        max_job_memory_bytes: Some(2 << 30),
        // QEMU compiles ARM instructions locally in its confined process.
        allow_dynamic_code: true,
    };
    tokio::task::spawn_blocking(move || spawn_in_appcontainer(&spec))
        .await
        .context(START)?
        .context(START)
}

// QEMU's Windows console filter drops raw CRs from the input pipe. JSON
// escapes CRs in strings. Prefix it with whitespace when the four-byte length
// itself contains a CR. The guest reads the same length-framed JSON protocol.
#[cfg(windows)]
pub(super) fn pad_request(bytes: &mut Vec<u8>) {
    let n = bytes.len();
    while bytes.len().to_be_bytes().contains(&b'\r') {
        bytes.push(b' ');
    }
    if bytes.len() > n {
        bytes.rotate_left(n);
    }
}
