//! Live Windows kernel AppContainer break-out verification suite.
//!
//! Spawns a copy of this test binary inside real Windows AppContainer profiles (`ZeroNetwork` and
//! `P2pOutboundOnly`) and proves that WFP blocks internet, LAN, DNS, and live host loopback
//! sockets; NTFS blocks canary reads, read-only writes, host Named Pipes, and `WRITE_DAC`/
//! `WRITE_OWNER`; `CHILD_PROCESS_RESTRICTED` blocks spawning `cmd.exe`; and dropping/killing the
//! Job Object terminates a hung worker within 2 seconds.
#![cfg(windows)]

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;
use std::time::{Duration, Instant};

use cloak_win_sandbox::{
    AppContainerProfileId, AppContainerSpawnSpec, NetworkCapabilityPolicy, StdioPolicy,
    assert_current_process_in_appcontainer, probe_appcontainer_support, spawn_in_appcontainer,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
use windows_sys::Win32::Security::Isolation::DeriveAppContainerSidFromAppContainerName;
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, ACL_SIZE_INFORMATION, AclSizeInformation, DACL_SECURITY_INFORMATION,
    EqualSid, FreeSid, GetAce, GetAclInformation, PSECURITY_DESCRIPTOR, PSID,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, WRITE_DAC, WRITE_OWNER,
};
use windows_sys::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};
use windows_sys::Win32::System::SystemServices::ACCESS_ALLOWED_ACE_TYPE;

const PROBE_ENV: &str = "CLOAK_APPCONTAINER_BREAKOUT_MODE";

fn to_wide_null(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn copy_self_to_isolated_dir(dir: &Path) -> PathBuf {
    let dst = dir.join("cloak-ac-probe.exe");
    fs::copy(std::env::current_exe().expect("current_exe"), &dst).expect("copy test binary");
    dst
}

fn spawn_self_probe(
    profile: AppContainerProfileId,
    network: NetworkCapabilityPolicy,
    bin: &Path,
    cwd: &Path,
    ro_dirs: Vec<PathBuf>,
    rw_dirs: Vec<PathBuf>,
    extra_env: Vec<(OsString, OsString)>,
) -> cloak_win_sandbox::ConfinedWinChild {
    spawn_in_appcontainer(&AppContainerSpawnSpec {
        profile,
        network,
        stdio: StdioPolicy::PipedStdioNullStderr,
        executable: bin.to_path_buf(),
        args: vec![
            OsString::from("--exact"),
            OsString::from("appcontainer_child_probe_entry"),
            OsString::from("--nocapture"),
        ],
        working_dir: cwd.to_path_buf(),
        env: extra_env,
        readonly_dirs: ro_dirs,
        readwrite_dirs: rw_dirs,
        max_active_processes: Some(1),
        max_job_memory_bytes: None,
        allow_dynamic_code: false,
    })
    .expect("spawn_in_appcontainer must succeed on Windows")
}

/// Child entry executed inside the real AppContainer when `CLOAK_APPCONTAINER_BREAKOUT_MODE` is set.
#[test]
fn appcontainer_child_probe_entry() {
    let Ok(mode) = std::env::var(PROBE_ENV) else {
        return;
    };
    let mut out = std::io::stdout().lock();
    let emit = |out: &mut std::io::StdoutLock<'_>, key: &str, ok: bool, detail: &str| {
        let _ = writeln!(out, "PROBE {key}={ok} {detail}");
        let _ = out.flush();
    };

    if mode == "hang" {
        let _ = writeln!(out, "PROBE ready=true");
        let _ = out.flush();
        std::thread::sleep(Duration::from_secs(30));
        return;
    }

    if mode == "p2p_loopback" {
        let self_ok = assert_current_process_in_appcontainer(NetworkCapabilityPolicy::P2pOutboundOnly).is_ok();
        emit(&mut out, "self_p2p", self_ok, "");
        let port: u16 = std::env::var("CLOAK_PROBE_LOOPBACK_PORT").unwrap().parse().unwrap();
        let blocked = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).is_err();
        emit(&mut out, "loopback_blocked", blocked, "");
        return;
    }

    let self_zero = assert_current_process_in_appcontainer(NetworkCapabilityPolicy::ZeroNetwork).is_ok();
    emit(&mut out, "self_zero", self_zero, "");

    let port: u16 = std::env::var("CLOAK_PROBE_LOOPBACK_PORT").unwrap().parse().unwrap();
    let tcp_loopback_blocked =
        TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).is_err();
    emit(&mut out, "tcp_loopback_blocked", tcp_loopback_blocked, "");

    let tcp_public_blocked =
        TcpStream::connect_timeout(&([1, 1, 1, 1], 443).into(), Duration::from_secs(2)).is_err();
    emit(&mut out, "tcp_public_blocked", tcp_public_blocked, "");

    let udp_port: u16 = std::env::var("CLOAK_PROBE_UDP_PORT").unwrap().parse().unwrap();
    let udp_no_reply = match UdpSocket::bind("0.0.0.0:0") {
        Err(_) => true,
        Ok(sock) => {
            let _ = sock.set_read_timeout(Some(Duration::from_millis(400)));
            // WFP drops connectionless AppContainer UDP at ALE_AUTH_CONNECT after AFD buffers
            // `send_to`, so `send_to` may return `Ok` while zero bytes leave the container;
            // we prove zero delivery both by sending a real DNS query to 1.1.1.1:53 (no reply)
            // and by asserting on the host that `127.0.0.1:udp_port` receives zero bytes.
            const DNS_QUERY: [u8; 29] = [
                0x12, 0x34, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x07, b'e', b'x', b'a', b'm', b'p', b'l', b'e', 0x03, b'c', b'o', b'm',
                0x00, 0x00, 0x01, 0x00, 0x01,
            ];
            let _ = sock.send_to(b"udp-escape-loopback", (Ipv4Addr::LOCALHOST, udp_port));
            let _ = sock.send_to(&DNS_QUERY, (Ipv4Addr::new(1, 1, 1, 1), 53));
            let mut reply = [0u8; 64];
            sock.recv_from(&mut reply).is_err()
        }
    };
    emit(&mut out, "udp_no_reply", udp_no_reply, "");

    let dns_blocked = ("example.com", 443).to_socket_addrs().is_err();
    emit(&mut out, "dns_blocked", dns_blocked, "");

    let canary = PathBuf::from(std::env::var_os("CLOAK_PROBE_CANARY").unwrap());
    emit(&mut out, "canary_read_blocked", fs::read(&canary).is_err(), "");

    let ro_dir = PathBuf::from(std::env::var_os("CLOAK_PROBE_RO_DIR").unwrap());
    emit(&mut out, "ro_read_ok", fs::read(ro_dir.join("allowed.txt")).is_ok(), "");
    emit(&mut out, "ro_write_blocked", fs::write(ro_dir.join("pwn.txt"), b"x").is_err(), "");

    let rw_dir = PathBuf::from(std::env::var_os("CLOAK_PROBE_RW_DIR").unwrap());
    emit(&mut out, "rw_write_ok", fs::write(rw_dir.join("ok.txt"), b"hello").is_ok(), "");

    let rw_w = to_wide_null(rw_dir.as_os_str());
    let write_dac_blocked = unsafe {
        let h = CreateFileW(
            rw_w.as_ptr(),
            WRITE_DAC | WRITE_OWNER,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            ptr::null_mut(),
        );
        if h != INVALID_HANDLE_VALUE && !h.is_null() {
            CloseHandle(h);
            false
        } else {
            true
        }
    };
    emit(&mut out, "write_dac_blocked", write_dac_blocked, "");

    let pipe_name = std::env::var_os("CLOAK_PROBE_HOST_PIPE").unwrap();
    let pipe_w = to_wide_null(&pipe_name);
    let pipe_blocked = unsafe {
        let h = CreateFileW(
            pipe_w.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        );
        if h != INVALID_HANDLE_VALUE && !h.is_null() {
            CloseHandle(h);
            false
        } else {
            true
        }
    };
    emit(&mut out, "host_pipe_blocked", pipe_blocked, "");

    let sys_root = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    let cmd_exe = PathBuf::from(sys_root).join("System32").join("cmd.exe");
    let spawn_blocked = Command::new(&cmd_exe).args(["/c", "echo escaped"]).status().is_err();
    emit(&mut out, "child_spawn_blocked", spawn_blocked, "");
}

fn parse_probes(stdout: fs::File) -> std::collections::BTreeMap<String, bool> {
    let mut map = std::collections::BTreeMap::new();
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(rest) = line.strip_prefix("PROBE ") {
            let kv = rest.split_once(' ').map_or(rest, |(kv, _)| kv);
            if let Some((k, v)) = kv.split_once('=') {
                map.insert(k.to_string(), v == "true");
            }
        }
    }
    map
}

fn assert_dir_ace_excludes_write_dac_and_owner(dir: &Path, profile: AppContainerProfileId) {
    let name_w: Vec<u16> = profile.name().encode_utf16().chain(std::iter::once(0)).collect();
    let mut sid: PSID = ptr::null_mut();
    let hr = unsafe { DeriveAppContainerSidFromAppContainerName(name_w.as_ptr(), &raw mut sid) };
    assert!(hr >= 0 && !sid.is_null(), "DeriveAppContainerSid failed: 0x{:08x}", hr as u32);
    let dir_w = to_wide_null(dir.as_os_str());
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
    let rc = unsafe {
        GetNamedSecurityInfoW(
            dir_w.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut dacl,
            ptr::null_mut(),
            &raw mut sd,
        )
    };
    assert_eq!(rc, ERROR_SUCCESS);
    let mut info = ACL_SIZE_INFORMATION { AceCount: 0, AclBytesInUse: 0, AclBytesFree: 0 };
    assert_ne!(
        unsafe {
            GetAclInformation(
                dacl,
                (&raw mut info).cast(),
                size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        },
        0
    );
    let mut found_profile_ace = false;
    for i in 0..info.AceCount {
        let mut raw_ace: *mut core::ffi::c_void = ptr::null_mut();
        if unsafe { GetAce(dacl, i, &raw mut raw_ace) } != 0 && !raw_ace.is_null() {
            let ace = unsafe { &*(raw_ace.cast::<ACCESS_ALLOWED_ACE>()) };
            if u32::from(ace.Header.AceType) == ACCESS_ALLOWED_ACE_TYPE {
                let ace_sid: PSID = (&raw const ace.SidStart).cast_mut().cast();
                if unsafe { EqualSid(ace_sid, sid) } != 0 {
                    found_profile_ace = true;
                    assert_eq!(
                        ace.Mask & (WRITE_DAC | WRITE_OWNER),
                        0,
                        "AppContainer ACE must never grant WRITE_DAC or WRITE_OWNER (mask=0x{:x})",
                        ace.Mask
                    );
                }
            }
        }
    }
    unsafe {
        LocalFree(sd);
        FreeSid(sid);
    }
    assert!(found_profile_ace, "expected AppContainer profile ACE on readwrite_dir while child is active");
}

#[test]
fn zero_network_and_p2p_appcontainer_enforce_all_kernel_boundaries() {
    if std::env::var_os(PROBE_ENV).is_some() {
        return;
    }
    assert!(
        assert_current_process_in_appcontainer(NetworkCapabilityPolicy::ZeroNetwork).is_err(),
        "unconfined test host must fail self-confinement audit"
    );
    let probe = probe_appcontainer_support();
    assert!(probe.supported, "AppContainer probe must succeed on Windows: {probe:?}");

    let tmp = tempfile::tempdir().unwrap();
    let bin_dir = tmp.path().join("bin");
    let ro_dir = tmp.path().join("ro");
    let rw_dir = tmp.path().join("rw");
    let vault_dir = tmp.path().join("vault");
    for d in [&bin_dir, &ro_dir, &rw_dir, &vault_dir] {
        fs::create_dir_all(d).unwrap();
    }
    let bin = copy_self_to_isolated_dir(&bin_dir);
    fs::write(ro_dir.join("allowed.txt"), b"public-pack").unwrap();
    let canary = vault_dir.join("seed-phrase.txt");
    fs::write(&canary, b"TOP-SECRET-CANARY").unwrap();

    // Start live host loopback TCP + UDP listeners and a host Named Pipe to prove WFP & ACL confinement.
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let udp_listener = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
    udp_listener.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    let udp_port = udp_listener.local_addr().unwrap().port();
    let pipe_name = format!(r"\\.\pipe\cloak-ac-canary-{}", std::process::id());
    let pipe_w = to_wide_null(std::ffi::OsStr::new(&pipe_name));
    let pipe_handle = unsafe {
        CreateNamedPipeW(
            pipe_w.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_WAIT,
            1,
            1024,
            1024,
            0,
            ptr::null(),
        )
    };
    assert!(pipe_handle != INVALID_HANDLE_VALUE && !pipe_handle.is_null());

    // 1. ZeroNetwork AppContainer: test all 11 invariants + live host-side DACL inspection.
    let mut child = spawn_self_probe(
        AppContainerProfileId::AztecHelper,
        NetworkCapabilityPolicy::ZeroNetwork,
        &bin,
        &rw_dir,
        vec![ro_dir.clone()],
        vec![rw_dir.clone()],
        vec![
            (OsString::from(PROBE_ENV), OsString::from("zero_net")),
            (OsString::from("CLOAK_PROBE_LOOPBACK_PORT"), OsString::from(port.to_string())),
            (OsString::from("CLOAK_PROBE_UDP_PORT"), OsString::from(udp_port.to_string())),
            (OsString::from("CLOAK_PROBE_CANARY"), canary.as_os_str().to_os_string()),
            (OsString::from("CLOAK_PROBE_RO_DIR"), ro_dir.as_os_str().to_os_string()),
            (OsString::from("CLOAK_PROBE_RW_DIR"), rw_dir.as_os_str().to_os_string()),
            (OsString::from("CLOAK_PROBE_HOST_PIPE"), OsString::from(&pipe_name)),
        ],
    );
    assert_dir_ace_excludes_write_dac_and_owner(&rw_dir, AppContainerProfileId::AztecHelper);
    let stdout = child.take_stdout().expect("piped stdout");
    let probes = parse_probes(stdout);
    let exit_code = child.wait().expect("wait child");
    drop(child);
    assert_eq!(exit_code, 0, "zero_net probe child exited {exit_code}: {probes:?}");
    for key in [
        "self_zero",
        "tcp_loopback_blocked",
        "tcp_public_blocked",
        "udp_no_reply",
        "dns_blocked",
        "canary_read_blocked",
        "ro_read_ok",
        "ro_write_blocked",
        "rw_write_ok",
        "write_dac_blocked",
        "host_pipe_blocked",
        "child_spawn_blocked",
    ] {
        assert_eq!(probes.get(key), Some(&true), "invariant {key} failed: {probes:?}");
    }
    let mut udp_buf = [0u8; 64];
    assert!(
        udp_listener.recv_from(&mut udp_buf).is_err(),
        "ZeroNetwork AppContainer UDP datagram must be dropped by WFP before reaching live host listener"
    );
    assert_eq!(fs::read(&canary).unwrap(), b"TOP-SECRET-CANARY");
    assert_eq!(fs::read(rw_dir.join("ok.txt")).unwrap(), b"hello");

    // 2. P2pOutboundOnly AppContainer: must ALSO block host loopback 127.0.0.1 (protects Door :8742).
    let mut p2p_child = spawn_self_probe(
        AppContainerProfileId::ModelShareDownload,
        NetworkCapabilityPolicy::P2pOutboundOnly,
        &bin,
        &ro_dir,
        vec![ro_dir.clone()],
        vec![],
        vec![
            (OsString::from(PROBE_ENV), OsString::from("p2p_loopback")),
            (OsString::from("CLOAK_PROBE_LOOPBACK_PORT"), OsString::from(port.to_string())),
        ],
    );
    let p2p_probes = parse_probes(p2p_child.take_stdout().unwrap());
    assert_eq!(p2p_child.wait().unwrap(), 0, "p2p probe exited non-zero: {p2p_probes:?}");
    assert_eq!(p2p_probes.get("self_p2p"), Some(&true), "{p2p_probes:?}");
    assert_eq!(p2p_probes.get("loopback_blocked"), Some(&true), "{p2p_probes:?}");

    // 3. Hung child teardown via Job Object must finish in < 2s.
    let mut hung = spawn_self_probe(
        AppContainerProfileId::OfflineMedia,
        NetworkCapabilityPolicy::ZeroNetwork,
        &bin,
        &ro_dir,
        vec![ro_dir.clone()],
        vec![],
        vec![(OsString::from(PROBE_ENV), OsString::from("hang"))],
    );
    let rdr = BufReader::new(hung.take_stdout().unwrap());
    for line in rdr.lines().map_while(Result::ok) {
        if line.contains("PROBE ready=true") {
            break;
        }
    }
    let t0 = Instant::now();
    hung.kill().unwrap();
    let elapsed = t0.elapsed();
    assert!(elapsed < Duration::from_secs(2), "Job teardown exceeded 2s: {elapsed:?}");

    unsafe { CloseHandle(pipe_handle) };
    drop(listener);
}
