use std::sync::Arc;

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use cloak_core::{
    SecurityProfile,
    secrets_broker::{ApproverFn, SecretsBroker},
};

#[test]
fn security_profile_blocks_cloud_integrations_under_anon_and_local() {
    assert!(!SecurityProfile::LocalOnly.allows_cloud_integrations());
    assert!(!SecurityProfile::AnonCloud.allows_cloud_integrations());
    assert!(SecurityProfile::AnonCloud.allows_any_cloud());
    assert!(SecurityProfile::PrivateCloud.allows_cloud_integrations());
}

#[test]
fn secrets_broker_add_replace_remove_known_host_is_owner_only() {
    #[cfg(unix)]
    let tmp = tempfile::Builder::new()
        .prefix("sb")
        .tempdir_in("/tmp")
        .expect("short tempdir in /tmp for macOS SUN_LEN");
    #[cfg(not(unix))]
    let tmp = tempfile::Builder::new()
        .prefix("sb")
        .tempdir()
        .expect("tempdir for secrets broker test");
    let approver: ApproverFn = Arc::new(|_, _| (false, "denied".into()));
    let broker = SecretsBroker::new(tmp.path(), approver, None);

    let key_a = B64.encode(b"ssh-ed25519-key-material-alpha-001");
    let key_b = B64.encode(b"ssh-ed25519-key-material-bravo-002");

    broker
        .add_known_host_line("devbox", &format!("devbox ssh-ed25519 {key_a}"), false)
        .expect("add initial known host");
    let first = broker.list_known_hosts();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].alias, "devbox");
    let fp_a = first[0].fingerprint.clone();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(broker.known_hosts_path())
            .expect("known_hosts metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    broker
        .add_known_host_line("devbox", &format!("devbox ssh-ed25519 {key_b}"), true)
        .expect("replace known host");
    let replaced = broker.list_known_hosts();
    assert_eq!(replaced.len(), 1);
    assert_ne!(replaced[0].fingerprint, fp_a);

    broker.remove_known_host("devbox").expect("remove known host");
    assert!(broker.list_known_hosts().is_empty());
}

#[cfg(unix)]
#[test]
fn unix_socket_bind_sets_owner_only_permissions_without_temp_leftovers() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::Builder::new()
        .prefix("sb")
        .tempdir_in("/tmp")
        .expect("short tempdir in /tmp for macOS SUN_LEN");
    let approver: ApproverFn = Arc::new(|_, _| (false, "denied".into()));
    let broker = Arc::new(SecretsBroker::new(tmp.path(), approver, None));
    broker.start("devbox").expect("start broker");

    for sock in [broker.secrets_socket_path(), broker.agent_socket_path()] {
        let mode = std::fs::metadata(&sock)
            .expect("socket metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "socket {:?} must be 0600", sock);
    }

    let leftovers: Vec<_> = std::fs::read_dir(&broker.base_dir)
        .expect("read broker dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".sock.tmp."))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp sockets: {leftovers:?}");

    broker.stop();
}
