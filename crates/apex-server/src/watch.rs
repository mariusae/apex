//! Watching the files behind buffers (§9). Parent directories are watched,
//! not files: editors and `git checkout` replace files by rename, which
//! breaks per-file watches. Events name paths; the server decides what
//! they mean by hashing.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

pub struct Watches {
    /// The watcher's thread (`watching`), told which directories to
    /// start and stop watching; none when the OS gave no watcher.
    watcher: Option<Sender<Ask>>,
    dirs: BTreeSet<PathBuf>,
    /// What was last asked for, before the directories were checked to
    /// exist: the same ask again is answered without touching the disk
    /// (a sync runs after every message the daemon handles).
    asked: BTreeSet<PathBuf>,
    /// Canonical directory → the directory as buffers name it. FSEvents
    /// reports `/private/var/...` for a file opened as `/var/...`.
    canonical: HashMap<PathBuf, PathBuf>,
    /// What we last wrote to each path, so our own `Put` is not a change.
    pub written: HashMap<PathBuf, String>,
}

/// What the watcher's thread is asked to do.
enum Ask {
    Watch(PathBuf),
    Unwatch(PathBuf),
}

/// The watcher, on a thread of its own: starting a watch can take the OS
/// seconds (FSEvents, when much else is starting one), and whoever asks
/// -- the daemon, between two messages -- is not kept for it. What
/// changes before a watch has started is found by the server's look at
/// each file every so often (`Server::rescan`).
fn watching(mut w: RecommendedWatcher, asks: Receiver<Ask>) {
    for ask in asks {
        let _ = match ask {
            Ask::Watch(d) => w.watch(&d, RecursiveMode::NonRecursive),
            Ask::Unwatch(d) => w.unwatch(&d),
        };
    }
}

impl Watches {
    /// `on_change` is called from the watcher's thread with each changed
    /// path.
    pub fn new(on_change: impl Fn(PathBuf) + Send + 'static) -> Watches {
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                // reads are not changes: on Linux every open of a watched
                // file is an event, our own reads included, and forwarding
                // those fed a loop that read the file again
                if !is_change(&ev.kind) {
                    return;
                }
                for p in ev.paths {
                    on_change(p);
                }
            }
        })
        .ok()
        .map(|w| {
            let (tx, rx) = channel();
            std::thread::spawn(move || watching(w, rx));
            tx
        });
        Watches { watcher, dirs: BTreeSet::new(), asked: BTreeSet::new(), canonical: HashMap::new(), written: HashMap::new() }
    }

    /// Watch exactly the parent directories of `files`, and `dirs`
    /// themselves (directory windows list their entries).
    pub fn sync<'a>(&mut self, files: impl Iterator<Item = &'a Path>, dirs: impl Iterator<Item = &'a Path>) {
        let asked: BTreeSet<PathBuf> = files.filter_map(|f| f.parent().map(Path::to_path_buf)).chain(dirs.map(Path::to_path_buf)).collect();
        if asked == self.asked {
            return;
        }
        let want: BTreeSet<PathBuf> = asked.iter().filter(|d| d.is_dir()).cloned().collect();
        self.asked = asked;
        let Some(w) = self.watcher.as_ref() else { return };
        for d in self.dirs.difference(&want) {
            let _ = w.send(Ask::Unwatch(d.clone()));
        }
        for d in want.difference(&self.dirs) {
            let _ = w.send(Ask::Watch(d.clone()));
        }
        self.canonical = want.iter().filter_map(|d| std::fs::canonicalize(d).ok().map(|c| (c, d.clone()))).collect();
        self.dirs = want;
    }
}

/// An event that may have changed a file's contents or existence: a
/// write, a creation, a removal, a rename; not an open or a read.
pub fn is_change(kind: &notify::EventKind) -> bool {
    use notify::EventKind::*;
    match kind {
        Access(_) | Other => false,
        Any | Create(_) | Modify(_) | Remove(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::is_change;
    use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind};
    use notify::EventKind;

    #[test]
    fn reads_are_not_changes() {
        assert!(!is_change(&EventKind::Access(AccessKind::Open(AccessMode::Read))));
        assert!(!is_change(&EventKind::Access(AccessKind::Close(AccessMode::Read))));
        assert!(!is_change(&EventKind::Other));
        assert!(is_change(&EventKind::Modify(ModifyKind::Any)));
        assert!(is_change(&EventKind::Create(CreateKind::File)));
        assert!(is_change(&EventKind::Remove(RemoveKind::File)));
        assert!(is_change(&EventKind::Any));
    }
}

impl Watches {
    /// The next `sync` checks again which directories asked for are
    /// there to watch (one made since is watched then).
    pub fn recheck(&mut self) {
        self.asked.clear();
    }

    /// The path of an event, as the buffers name it.
    pub fn as_named(&self, p: &Path) -> PathBuf {
        if let (Some(parent), Some(file)) = (p.parent(), p.file_name()) {
            if let Some(d) = self.canonical.get(parent) {
                return d.join(file);
            }
        }
        p.to_path_buf()
    }
}
