//! Saved-conversation interaction, two-window draft/queue recovery, and voluntary-quit save UI
//! for the joint GPUI Milestone 1 vertical slice (`Protocol Rev 1.1`).
//!
//! Ownership: Astra (`codex/cloak-orbit`) delivers the implementation patch into this module from
//! a separate checkout against the pinned `DesktopService::chat_*` signatures in
//! `desktop/crates/cloak-desktop-service/src/domains/workspace_agent/saved_chat.rs`.
//! Neon (`feat/gpui-unified`) owns shell wiring, service/platform internals, and automated tests.
