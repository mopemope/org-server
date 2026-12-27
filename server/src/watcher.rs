use crate::{config::Config, parse::parse_org_file};
use notify_debouncer_mini::{
    DebouncedEventBatch, new_debouncer_opt,
    notify::{self, RecommendedWatcher, RecursiveMode},
};
use org_parser::Org;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{RwLock, mpsc};
use tracing::warn;
use walkdir::WalkDir;

pub type OrgCache = Arc<RwLock<HashMap<PathBuf, Org>>>;

struct OrgWatcher {
    cache: OrgCache,
    reminders: mpsc::Sender<Org>,
}

impl OrgWatcher {
    async fn forget(&self, path: &Path) {
        if self.cache.write().await.remove(path).is_some() {
            let _ = self
                .reminders
                .send(Org {
                    filename: Some(path.display().to_string()),
                    ..Default::default()
                })
                .await;
        }
    }

    async fn refresh(&self, path: &Path) {
        if path.extension().is_none_or(|ext| ext != "org") {
            return;
        }
        // Scans and individual events must agree about symlinks.
        match tokio::fs::canonicalize(path).await {
            Ok(target) if target == path && target.is_file() => {}
            Ok(_) => return self.forget(path).await,
            Err(e) => {
                if !matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) {
                    warn!(?path, %e, "Cannot inspect Org file");
                }
                return self.forget(path).await;
            }
        }
        match parse_org_file(path).await {
            Ok(org) => {
                self.cache
                    .write()
                    .await
                    .insert(path.to_owned(), org.clone());
                let _ = self.reminders.send(org).await;
            }
            Err(e) => {
                warn!(?path, %e, "Cannot refresh Org file");
                self.forget(path).await;
            }
        }
    }

    async fn rescan(&self, root: &Path) {
        let mut paths: HashSet<_> = self
            .cache
            .read()
            .await
            .keys()
            .filter(|p| p.starts_with(root))
            .cloned()
            .collect();
        for entry in WalkDir::new(root).follow_root_links(false) {
            match entry {
                Ok(entry) if entry.file_type().is_file() => {
                    paths.insert(entry.into_path());
                }
                Err(e) => warn!(%e, "Cannot scan path"),
                _ => {}
            }
        }
        for path in paths {
            self.refresh(&path).await;
        }
    }

    async fn changed(&self, path: &Path) {
        if path.is_dir()
            || self
                .cache
                .read()
                .await
                .keys()
                .any(|p| p != path && p.starts_with(path))
        {
            self.rescan(path).await;
        }
        self.refresh(path).await;
    }
}

pub async fn watch_files(
    config: &Config,
    reminders: mpsc::Sender<Org>,
) -> notify::Result<OrgCache> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let settings = notify_debouncer_mini::Config::default()
        .with_timeout(Duration::from_millis(500))
        .with_notify_config(
            notify::Config::default()
                .with_event_kinds(notify::EventKindMask::CORE)
                .with_follow_symlinks(false),
        );
    let mut debouncer = new_debouncer_opt::<_, RecommendedWatcher>(settings, tx)?;
    let watcher = OrgWatcher {
        cache: OrgCache::default(),
        reminders,
    };
    let roots: Vec<_> = config.org_path.iter().map(PathBuf::from).collect();
    for root in &roots {
        if let Err(e) = debouncer.watcher().watch(root, RecursiveMode::Recursive) {
            warn!(?root, %e, "Cannot watch Org directory");
        }
    }
    for root in &roots {
        watcher.rescan(root).await;
    }
    let cache = Arc::clone(&watcher.cache);
    tokio::spawn(async move {
        let _debouncer = debouncer;
        while let Some(batch) = rx.recv().await {
            match batch {
                Ok(DebouncedEventBatch::Events(events)) => {
                    for event in events {
                        watcher.changed(&event.path).await;
                    }
                }
                Ok(_) => {
                    for root in &roots {
                        watcher.rescan(root).await;
                    }
                }
                Err(e) => warn!(%e, "Org watcher error"),
            }
        }
    });
    Ok(cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rescan_and_directory_events_reconcile_managed_files() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("projects");
        std::fs::create_dir(&folder).unwrap();
        let path = folder.join("notes.org");
        std::fs::write(&path, "* First\n").unwrap();
        std::fs::write(folder.join("notes.txt"), "* Ignore\n").unwrap();
        let (tx, mut rx) = mpsc::channel(4);
        let watcher = OrgWatcher {
            cache: OrgCache::default(),
            reminders: tx,
        };
        watcher.rescan(dir.path()).await;
        assert_eq!(watcher.cache.read().await.len(), 1);
        assert_eq!(rx.try_recv().unwrap().sections[0].title, "First");
        std::fs::write(&path, "* Second\n").unwrap();
        watcher.changed(&path).await;
        assert_eq!(rx.try_recv().unwrap().sections[0].title, "Second");
        std::fs::remove_dir_all(&folder).unwrap();
        watcher.changed(&folder).await;
        assert!(watcher.cache.read().await.is_empty());
        assert!(rx.try_recv().unwrap().sections.is_empty());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod native_tests {
    use super::*;

    #[tokio::test]
    async fn watcher_delivers_writes_and_stays_quiet_after_reads() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("tasks.org");
        std::fs::write(&path, "* First\n")?;
        let config = Config {
            org_path: vec![root.path().display().to_string()],
            server_host: "localhost".into(),
            server_port: 0,
            mcp_host: "localhost".into(),
            mcp_port: 0,
            mcp_allowed_hosts: vec![],
            mcp_allowed_origins: vec![],
        };
        let (tx, mut rx) = mpsc::channel(10);
        let cache = watch_files(&config, tx).await?;
        assert_eq!(rx.try_recv()?.sections[0].title, "First");
        std::fs::write(&path, "* Second\n")?;
        let update = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await?
            .unwrap();
        assert_eq!(update.sections[0].title, "Second");
        std::fs::read(&path)?;
        assert!(
            tokio::time::timeout(Duration::from_millis(1500), rx.recv())
                .await
                .is_err()
        );
        assert_eq!(cache.read().await[&path].sections[0].title, "Second");
        Ok(())
    }
}

#[cfg(test)]
mod stale_tests {
    use super::*;

    #[tokio::test]
    async fn invalid_text_clears_cached_tasks_and_reminders_until_recovery() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("notes.org");
        let (tx, mut rx) = mpsc::channel(4);
        let watcher = OrgWatcher {
            cache: OrgCache::default(),
            reminders: tx,
        };
        std::fs::write(&path, "* TODO Old\nDEADLINE: <2099-01-01>\n")?;
        watcher.changed(&path).await;
        let old = rx.try_recv()?;
        assert!(!old.get_reminders().is_empty());
        std::fs::write(&path, b"invalid: \xff")?;
        watcher.changed(&path).await;
        assert!(watcher.cache.read().await.is_empty());
        let clear = rx.try_recv()?;
        assert_eq!(clear.filename, old.filename);
        assert!(clear.get_reminders().is_empty());
        std::fs::write(&path, "* TODO New\n")?;
        watcher.changed(&path).await;
        assert_eq!(rx.try_recv()?.sections[0].title, "New");
        assert_eq!(watcher.cache.read().await[&path].sections[0].title, "New");
        Ok(())
    }

    #[tokio::test]
    async fn replacing_a_directory_with_a_file_removes_cached_descendants() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path().canonicalize()?.join("project");
        std::fs::create_dir(&folder)?;
        let path = folder.join("notes.org");
        std::fs::write(&path, "* TODO Old\n")?;
        let (tx, mut rx) = mpsc::channel(4);
        let watcher = OrgWatcher {
            cache: OrgCache::default(),
            reminders: tx,
        };
        watcher.changed(&folder).await;
        let old = rx.try_recv()?;
        std::fs::rename(&folder, dir.path().join("moved"))?;
        std::fs::write(&folder, "ordinary file")?;
        watcher.changed(&folder).await;
        assert!(watcher.cache.read().await.is_empty());
        let clear = rx.try_recv()?;
        assert_eq!(clear.filename, old.filename);
        assert!(clear.sections.is_empty());
        Ok(())
    }
}
