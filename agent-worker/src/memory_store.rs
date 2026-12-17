//! Strict in-memory storage and zero-shell/zero-disk Nanocode runtime defaults.
//!
//! Installs a RAM-only `ExternalStore` before Nanocode starts so `gatelog::spill`
//! never opens or unlinks temporary spill files on disk.

use std::collections::HashMap;
use std::ffi::OsString;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use nanocode::Absent;
use nanocode_agent::CheckpointFormats;
use nanocode_agent_config::configuration::{HostServices, RuntimeBackend, RuntimeDefaults};
use nanocode_agent_core::backend::BackendFuture;
use nanocode_agent_core::{Agent, AgentHandle, BackendId, Result as AgentResult};
use nanocode_backend_pi::PiCheckpointFormat;
use nanocode_durability::{MemoryStore, SessionStore, SharedStore};
use nanocode_process_contracts::{
    ExecCommand, ExecCommandResult, ForegroundCommand, ForegroundExecutor, ForegroundOutput,
    ProcessExecutors, ProcessFuture, ShellExecutor, WriteStdin,
};
use nanocode_sync::{ExternalStore, install_external_store};
use nanocode_tool_contracts::{Tool, ToolError};
use nanocode_tool_host::attachment::{ProcessRouteStore, RunnerRouting};
use nanocode_tool_host::embedded::HostFuture;
use nanocode_tool_host::{Tools, ToolsBuildError};
use serde_json::Value;

/// Maximum RAM allocated to the external blob store before refusing new writes (32 MiB).
pub const MAX_EXTERNAL_RAM_BYTES: usize = 32 * 1024 * 1024;

/// RAM-only `ExternalStore` that never opens or writes temporary spill files.
pub struct MemoryOnlyExternalStore {
    max_bytes: usize,
    inner: Mutex<MemoryExternalInner>,
}

#[derive(Default)]
struct MemoryExternalInner {
    used_bytes: usize,
    blobs: HashMap<u64, Vec<u8>>,
}

impl MemoryOnlyExternalStore {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            inner: Mutex::new(MemoryExternalInner::default()),
        }
    }

    #[cfg(test)]
    pub fn used_bytes(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .used_bytes
    }
}

impl ExternalStore for MemoryOnlyExternalStore {
    fn put(&self, id: u64, bytes: &[u8]) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let prev_len = guard.blobs.get(&id).map_or(0, Vec::len);
        let next_used = guard
            .used_bytes
            .saturating_sub(prev_len)
            .checked_add(bytes.len());
        let Some(next_used) = next_used.filter(|&used| used <= self.max_bytes) else {
            return false;
        };
        guard.blobs.insert(id, bytes.to_vec());
        guard.used_bytes = next_used;
        true
    }

    fn put_uncompressed(&self, id: u64, bytes: &[u8]) -> bool {
        self.put(id, bytes)
    }

    fn get(&self, id: u64) -> Option<Vec<u8>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .blobs
            .get(&id)
            .cloned()
    }

    fn drop_blob(&self, id: u64) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = guard.blobs.remove(&id) {
            guard.used_bytes = guard.used_bytes.saturating_sub(old.len());
        }
    }
}

static FALLBACK_TOKIO_HANDLE: Mutex<Option<tokio::runtime::Handle>> = Mutex::new(None);

struct TokioPlatformHost;

impl nanocode::platform::Host for TokioPlatformHost {
    fn now(&self) -> std::time::Instant {
        std::time::Instant::now()
    }

    fn system_time(&self) -> std::time::SystemTime {
        std::time::SystemTime::now()
    }

    fn sleep(&self, duration: std::time::Duration) -> nanocode::platform::HostFuture {
        Box::pin(async move {
            tokio::time::sleep(duration).await;
        })
    }

    fn fill_random(&self, bytes: &mut [u8]) -> std::io::Result<()> {
        let mut i = 0usize;
        while i < bytes.len() {
            let raw = *uuid::Uuid::new_v4().as_bytes();
            for &b in &raw[..6] {
                if i < bytes.len() {
                    bytes[i] = b;
                    i += 1;
                }
            }
        }
        Ok(())
    }

    fn spawn(&self, future: nanocode::platform::HostFuture) {
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(future);
        } else if let Some(handle) = FALLBACK_TOKIO_HANDLE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            handle.spawn(future);
        }
    }

    fn build(&self) -> Option<String> {
        Some("cloak-agent-v1".into())
    }
}

static TOKIO_PLATFORM_HOST: TokioPlatformHost = TokioPlatformHost;

/// Installs the global RAM-only `ExternalStore` and Tokio `platform::Host` bridge once at startup.
pub fn install_memory_only_external_store() {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        *FALLBACK_TOKIO_HANDLE
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(handle);
    }
    let _ = nanocode::platform::install(&TOKIO_PLATFORM_HOST);
    install_external_store(Arc::new(MemoryOnlyExternalStore::new(
        MAX_EXTERNAL_RAM_BYTES,
    )));
}

struct DeniedShell;

impl ShellExecutor for DeniedShell {
    fn execute<'a>(
        &'a self,
        _command: ExecCommand,
        _workspace: &'a Path,
    ) -> ProcessFuture<'a, ExecCommandResult> {
        Box::pin(async {
            ExecCommandResult::failed(
                std::time::Duration::ZERO,
                "Commands are disabled in Cloak Agent.".into(),
            )
        })
    }

    fn write_stdin(&self, _request: WriteStdin) -> ProcessFuture<'_, ExecCommandResult> {
        Box::pin(async {
            ExecCommandResult::failed(
                std::time::Duration::ZERO,
                "Commands are disabled in Cloak Agent.".into(),
            )
        })
    }

    fn terminate_all(&self) -> ProcessFuture<'_, ()> {
        Box::pin(async {})
    }
}

struct DeniedForeground;

impl ForegroundExecutor for DeniedForeground {
    fn execute<'a>(
        &'a self,
        _command: ForegroundCommand<'a>,
    ) -> ProcessFuture<'a, Result<ForegroundOutput, String>> {
        Box::pin(async { Err("Commands are disabled in Cloak Agent.".into()) })
    }
}

struct DeniedProcessExecutors;

impl ProcessExecutors for DeniedProcessExecutors {
    fn shell(&self, _environment: Vec<(OsString, OsString)>) -> Arc<dyn ShellExecutor> {
        Arc::new(DeniedShell)
    }

    fn foreground(&self) -> Arc<dyn ForegroundExecutor> {
        Arc::new(DeniedForeground)
    }
}

struct EmptyProcessRouteStore;

impl ProcessRouteStore for EmptyProcessRouteStore {
    fn load<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _session_id: &'life1 str,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Value>, ToolError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async { Ok(None) })
    }

    fn save<'life0, 'life1, 'async_trait>(
        &'life0 self,
        _session_id: &'life1 str,
        _routes: Value,
    ) -> Pin<Box<dyn Future<Output = Result<(), ToolError>> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async { Ok(()) })
    }
}

/// Zero-disk, zero-shell `HostServices` implementation for the confined Cloak worker.
pub struct CloakWorkerServices;

impl HostServices for CloakWorkerServices {
    fn shared_tools(&self, _remote: bool) -> BackendFuture<AgentResult<Vec<Arc<dyn Tool>>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn prepare_tools(
        &self,
        _handle: &AgentHandle,
        tools: Tools,
        _store: Option<SharedStore>,
    ) -> Result<Tools, ToolsBuildError> {
        Ok(tools)
    }

    fn process_executors(&self) -> Arc<dyn ProcessExecutors> {
        Arc::new(DeniedProcessExecutors)
    }

    fn runner_routing(&self) -> Option<RunnerRouting> {
        None
    }

    fn process_routes(&self, _store: SharedStore) -> Arc<dyn ProcessRouteStore> {
        Arc::new(EmptyProcessRouteStore)
    }

    fn register<'a>(
        &'a self,
        _agent: &'a Agent,
        _initial: bool,
    ) -> HostFuture<'a, AgentResult<()>> {
        Box::pin(async { Ok(()) })
    }

    fn unregister(&self, _session_id: &str) {}

    fn unavailable(&self) -> Option<String> {
        None
    }

    fn close(&self) {}

    fn shutdown(&self) -> BackendFuture<AgentResult<()>> {
        Box::pin(async { Ok(()) })
    }
}

/// Custom `RuntimeDefaults` that strictly prevents default SDK home/SQLite/shell/network use.
#[derive(Clone, Default)]
pub struct CloakWorkerDefaults;

impl CheckpointFormats for CloakWorkerDefaults {
    fn register_formats(store: &SessionStore) -> nanocode_durability::Result<()> {
        store.register_format(Arc::new(PiCheckpointFormat))?;
        Ok(())
    }
}

impl RuntimeDefaults for CloakWorkerDefaults {
    type Codex = Absent<nanocode::ClaudeHarness>;
    type Claude = Absent<nanocode::ClaudeHarness>;
    type Host = CloakWorkerServices;

    const BUILTIN_CODEC: bool = false;
    const SUBAGENTS: bool = false;

    fn preferred_backend(existing: &[BackendId]) -> Option<BackendId> {
        existing.first().cloned()
    }

    fn default_backends(_existing: &[BackendId]) -> Vec<Arc<dyn RuntimeBackend>> {
        Vec::new()
    }

    fn default_store() -> nanocode_durability::Result<SessionStore> {
        let store = SessionStore::new(MemoryStore::new()?)?;
        store.register_format(Arc::new(PiCheckpointFormat))?;
        Ok(store)
    }

    fn default_gates() -> Option<nanocode_durability::Result<Arc<nanocode::gates::GateFacts>>> {
        None
    }

    fn build(self) -> AgentResult<Arc<Self::Host>> {
        Ok(Arc::new(CloakWorkerServices))
    }

    fn disable_machine_tools(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_only_external_store_enforces_ram_cap_without_disk_spill() {
        let store = MemoryOnlyExternalStore::new(128 * 1024);
        let chunk = vec![0xAB; 96 * 1024];
        assert!(store.put_uncompressed(1, &chunk));
        assert_eq!(store.used_bytes(), 96 * 1024);
        assert_eq!(store.get(1).as_deref(), Some(chunk.as_slice()));
        assert!(!store.put_uncompressed(2, &chunk));
        store.drop_blob(1);
        assert_eq!(store.used_bytes(), 0);
        assert!(store.put_uncompressed(2, &chunk));
    }
}
