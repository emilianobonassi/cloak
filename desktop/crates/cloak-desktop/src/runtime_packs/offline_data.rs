//! Catalog datasets have their own storage and direct HTTPS policy, independent of runtime archives.
use super::*;
use crate::spheres::local::reject_windows_reparse_points;
use anyhow::ensure;
use cloak_core::build_https_download_client;
use cloak_core::storage::write_owner_only_atomically;
use std::sync::LazyLock;

pub(crate) static DATASETS: LazyLock<Vec<Dataset>> =
    LazyLock::new(|| serde_json::from_str(OFFLINE_DATASETS_JSON).expect("offline dataset catalog"));

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Dataset {
    pub id: &'static str,
    pub name: &'static str,
    pub subtitle_pc: &'static str,
    pub website_url: String,
    pub searchable: bool,
    pub files: Vec<DatasetFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DatasetFile {
    pub installed_name: String,
    pub url: String,
    pub bytes: u64,
    pub min_level: u8,
    pub extract_tar_gz: bool,
}

#[derive(Clone, Default)]
pub(crate) struct DatasetDisk {
    pub level: Option<u8>,
    pub installed: usize,
    pub complete: bool,
}

impl DatasetFile {
    fn size_path(&self, dir: &Path) -> PathBuf {
        dir.join(format!(".{}.size", self.installed_name))
    }

    fn installed(&self, dir: &Path) -> bool {
        let Ok(size) = read_bounded_json(&self.size_path(dir), 24) else {
            return false;
        };
        !self.extract_tar_gz
            && safe_regular_file_size(&dir.join(&self.installed_name))
                == Some(size.unwrap_or(self.bytes))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum DatasetAction {
    Level(u8),
    Download(u8),
    Cancel,
    Open,
    Remove,
}

impl Dataset {
    fn folder(&self, root: &Path) -> anyhow::Result<PathBuf> {
        let dir = root.join("offline-data").join(self.id);
        reject_symlink_path(&dir)?;
        reject_windows_reparse_points(&dir, "The dataset folder was redirected.")
            .map_err(io::Error::other)?;
        Ok(dir)
    }

    pub(super) fn scan(&self, root: &Path) -> DatasetDisk {
        let Ok(dir) = self.folder(root) else {
            return DatasetDisk::default();
        };
        let level = read_bounded_json(&dir.join(".level"), 8).ok().flatten();
        let target = level.unwrap_or(1);
        let selected = self.files.iter().filter(|f| f.min_level <= target);
        let total = selected.clone().count();
        let installed = selected.filter(|f| f.installed(&dir)).count();
        DatasetDisk {
            level,
            installed,
            complete: installed > 0 && installed == total,
        }
    }

    fn remove(&self, dir: &Path) -> io::Result<()> {
        let paths = self
            .files
            .iter()
            .flat_map(|f| [dir.join(&f.installed_name), f.size_path(dir)]);
        for path in paths.chain([dir.join(".level")]) {
            reject_symlink_path(&path)?;
            if path.is_file() {
                fs::remove_file(path)?;
            }
        }
        if fs::read_dir(dir)?.next().is_none() {
            fs::remove_dir(dir)?;
        }
        Ok(())
    }

    pub(super) async fn stage(
        &self,
        root: PathBuf,
        level: u8,
        fixture: Option<Arc<dyn http_client::HttpClient>>,
        tx: smol::channel::Sender<RuntimePackStatus>,
    ) -> anyhow::Result<tempfile::TempDir> {
        let dir = self.folder(&root)?;
        make_owner_only_dir(&dir)?;
        let stage = tempfile::tempdir_in(&dir)?;
        let files = self.files.iter().filter(|f| f.min_level <= level);
        let missing = files.filter(|f| !f.installed(&dir));
        let total_bytes = missing.clone().map(|f| f.bytes).sum();
        let (mut bytes_done, mut last) = (0, Instant::now());
        let client = build_https_download_client(Duration::from_secs(30), None, None, None)?;
        for file in missing {
            let mut response = if let Some(fixture) = &fixture {
                use smol::io::AsyncReadExt as _;
                let reply = fixture.get(&file.url, Default::default(), false).await?;
                let (parts, mut body) = reply.into_parts();
                let mut bytes = Vec::new();
                body.read_to_end(&mut bytes).await?;
                http_client::Response::from_parts(parts, bytes).into()
            } else {
                client.get(&file.url).send().await?
            };
            ensure!(response.status().as_u16() == 200, "Dataset unavailable.");
            // Catalog sizes are estimates. A publisher may update a file in place.
            let expected = response.content_length().unwrap_or(file.bytes);
            let start = bytes_done;
            let mut part = create_new_owner_only_file(&stage.path().join(&file.installed_name))?;
            while let Some(chunk) = response.chunk().await? {
                bytes_done += chunk.len() as u64;
                ensure!(
                    bytes_done - start <= expected,
                    "Dataset exceeds its listed size."
                );
                part.write_all(&chunk)?;
                if bytes_done == chunk.len() as u64 || last.elapsed() >= Duration::from_millis(100)
                {
                    let _ = tx.try_send(RuntimePackStatus::Downloading {
                        bytes_done,
                        total_bytes,
                        via_tor: false,
                    });
                    last = Instant::now();
                }
            }
            ensure!(
                expected > 0 && bytes_done - start == expected,
                "File size mismatch."
            );
            write_owner_only_atomically(
                &file.size_path(stage.path()),
                expected.to_string().as_bytes(),
            )?;
        }
        Ok(stage)
    }

    pub(super) fn publish(&self, root: &Path, stage: tempfile::TempDir) -> anyhow::Result<()> {
        let dir = self.folder(root)?;
        for file in &self.files {
            let src = stage.path().join(&file.installed_name);
            if src.is_file() {
                fs::rename(src, dir.join(&file.installed_name))?;
                fs::rename(file.size_path(stage.path()), file.size_path(&dir))?;
            }
        }
        Ok(())
    }
}

impl WindowRuntimePacksState {
    pub(super) fn finish_dataset(&mut self, ds: &Dataset, root: &Path, result: anyhow::Result<()>) {
        self.dataset_installed.insert(ds.id, ds.scan(root));
        self.statuses.remove(ds.id);
        if let Err(err) = result {
            self.statuses
                .insert(ds.id, RuntimePackStatus::Error(err.to_string()));
        }
    }
}

impl WorkspaceWindow {
    pub(crate) fn dataset_action(
        &mut self,
        ds: &'static Dataset,
        action: DatasetAction,
        cx: &mut Context<Self>,
    ) {
        use DatasetAction::*;
        let id = ds.id;
        let root = self.service.data_dir();
        if matches!(action, Cancel) {
            RuntimePacksGlobal::update_existing(cx, &self.window_id, |st| st.request_cancel(id));
            return self.set_local_status_notice(format!("Cancelled {} download.", ds.name), cx);
        }
        if let Download(level) = action {
            if self.require_local_downloads_allowed(cx) {
                let spec = RuntimePackSpec {
                    id,
                    title: ds.name,
                    group: RuntimePackGroup::LocalAi,
                    size_bytes: ds.files.iter().map(|f| f.bytes).sum(),
                    requires_tor: false,
                    note: ds.subtitle_pc,
                };
                self.start_pack_job(spec, PackRequest::Dataset(ds, level), cx);
            }
            return;
        }
        if self.is_any_break_ui_active(cx)
            || self.service.has_external_readonly_host()
            || !self.service.snapshot().is_ok_and(|s| !s.locked)
            || RuntimePacksGlobal::pack_in_use(&root, id, cx)
        {
            return;
        }
        let result = ds.folder(&root).and_then(|dir| {
            match action {
                Open => {
                    let name = ds.name;
                    ensure!(
                        ds.scan(&root).complete,
                        "{name} files are missing. Rescan the disk."
                    );
                    cx.open_with_system(&dir);
                }
                Remove => ds.remove(&dir)?,
                Level(n) => {
                    write_owner_only_atomically(&dir.join(".level"), n.to_string().as_bytes())?
                }
                _ => unreachable!(),
            }
            Ok(())
        });
        RuntimePacksGlobal::update_win(cx, &self.window_id, |st| {
            if matches!(action, Remove) && result.is_ok() {
                st.last_notice = Some(format!("Removed {}.", ds.name));
            }
            st.finish_dataset(ds, &root, result)
        });
        cx.notify();
    }
}
