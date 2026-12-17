# Desktop Workspace, Project Agent & Offline Recovery Guide

This desktop supplement ships inside every Regents Cloak install so you can set up a project, review file changes, troubleshoot isolated Linux checks, manage saved chats, or turn off cloud routing completely offline.

## Turn off cloud and work strictly offline {#turn-off-cloud}

To keep every chat, project read, and tool call strictly on your computer:

1. Open [Settings → General](cloak://settings/preferences) (`⌘,` on macOS, `Ctrl+,` on Windows and Linux).
2. Set **Allowed connections** to **Local only**, or toggle **Offline Session** to pause all cloud routes and update checks immediately.
3. Verify the top status bar displays **[L] On this device** or **[L] Strict Offline**.

In **Local only** or **Offline Session**, cloud providers, remote MCP sync, and automatic update checks are paused. Local models, your library, AI Profile, and this Cloak Guide continue working offline.

## First local project, Ask vs Agent & folder access {#ask-vs-agent}

- **Ask** answers questions using your message, attachments, and already permitted sources. It cannot edit project files or run commands. If you ask for an edit, Cloak offers **Switch to Agent** with the exact proposed scope.
- **Agent** works inside a single folder you pick via the native OS picker. Cloak displays the project name, where the model runs, and whether isolated checks are available before starting.
- **Cloud disclosure:** A folder read grant never authorizes sending files to a cloud provider. Before any cloud request involving a folder, Cloak shows the provider, eligible files, and cost limit so you can inspect, exclude, or switch to a local thread.

## Where did my files go? Review, Apply & Undo {#where-did-my-files-go}

If you are wondering *"where did my files go?"* or *"my changes disappeared"*:

1. **Before you click Apply changes:** Cloak never modifies your project files on disk during a run. Proposed edits stay in the review preview until you explicitly approve **Apply changes**.
2. **If you clicked Discard or closed an unsaved session:** Your original files were intentionally left untouched. Nothing was written or deleted.
3. **If another editor saved the file mid-review:** Cloak stops before writing, preserves your external edit, and offers **Review again** against the latest disk bytes.
4. **Undo a saved change:** While the saved files still match what Cloak wrote, click **Undo** to review and apply the reverse patch.
5. Open [Local → Memory & Projects](cloak://local/projects) to inspect active folder grants, project paths, and revocation controls.

## Isolated Linux checks unavailable {#linux-checks-unavailable}

Cloak runs project build and test commands inside an **execution-only networkless Linux guest** separate from the Sealed `zkAPI` guest. It never falls back to your host shell.

If Cloak reports **Linux checks unavailable**:

- **macOS (Apple Silicon):** Confirm macOS 26+ and install the signed **Execution-Only Linux Guest Pack** in [Local → Offline Packs](cloak://local/offline), or click **Rescan Disk** to detect already-placed files (runtime packs appear as **Installed (Unverified)**) and then click **Verify Disk** on the pack to check its SHA-256 checksums offline with zero network requests.
- **Linux (`x86_64`/`aarch64`):** Uses the KVM (`/dev/kvm`) + pinned Firecracker backend, available once a matching-architecture pinned guest pack and staged Firecracker/check-service binaries are published and installed.
- **Windows 11 (`x64`):** Uses the Hyper-V HCS backend (`computecore.dll` + `AF_HYPERV` `cloak-check-host.exe` helper, leaving WSL2 untouched), available once a matching-architecture pinned guest pack and helper binary are published and installed.
- **Intel macOS / unsupported architectures:** Isolated Linux checks are not supported.
- **Continue without checks:** Reading project files, reviewing exact diffs, and applying reviewed edits stay fully available on every OS even while isolated checks are unavailable.

## Delete a conversation & saved history {#delete-a-conversation}

To delete a conversation:

1. Open the conversation list in [Chat](cloak://chat), select the thread, and choose **Delete conversation**.
2. Deleting a conversation immediately stops any active turn, invalidates pending approvals, removes saved messages, drafts, and derived search entries, and prevents late events from restoring it.
3. Deleting a conversation does **not** undo file changes you already applied to a project folder, and cannot erase prompts previously sent to an external cloud provider.
4. To avoid saving new threads to disk, turn off **Save chat history** in [Settings → General](cloak://settings/preferences).

## Onefold guides, revocation & offline pack transfer {#onefold-and-offline-packs}

- Manage standing preferences and optional writing/coding guides in [Local → AI Profile](cloak://local/profile). Cloak imports selected Onefold folders read-only and never modifies external dotfiles unless you explicitly approve a share plan in [Connected Apps](cloak://apps).
- Turning off or revoking preferences immediately cancels affected runs and invalidates stale patch approvals; changes apply to new conversations.
- On an air-gapped machine, import local `.gguf` or MLX model weights offline in Chat or [Local → Models](cloak://local/local-models). For offline knowledge packs and optional runtime packs, copy the verified source files into Cloak's local `offline-data/` folder (knowledge datasets), `runtimes/guest/` folder (the **Execution-Only Linux Guest Pack**: `vmlinux` or manifest-pinned `Image` + `initrd.gz` on Linux `x86_64`; `Image` + `initrd.gz` on Apple Silicon macOS, Linux `aarch64`, and Windows `x64`), or `runtime-packs/` folder (directory runtime packs), then open [Local → Offline Packs](cloak://local/offline): click **Rescan Disk** to detect already-placed files (runtime packs appear as **Installed (Unverified)**), then click **Verify Disk** on the pack to check its SHA-256 checksums offline with zero network requests.
- If startup fails or memory is tight, unload unused models in [Local → Models](cloak://local/local-models) and check [Settings → Status & Proofs](cloak://settings/status).
