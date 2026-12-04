//! Loading models, textures and environments in the background.
//!
//! [`Assets::request`] returns a [`Handle`] at once. Worker threads read and decode the
//! file. [`Assets::poll`] collects what has finished, and [`Assets::get`] says whether a
//! handle is loading, ready or failed. Asking twice for the same file gives the same
//! handle; the cache holds it until [`Assets::forget`].
//!
//! A failed load is kept as an error message (a missing or corrupt asset never panics),
//! so the game can show a placeholder and say why.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::model::{Model, decode_image};
use crate::{ColorSpace, Environment, MeshTexture};

/// What to load.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A glTF model (`.glb`, `.gltf`).
    Model,
    /// A colour texture (PNG, JPEG), sRGB.
    Texture,
    /// A data texture (normal or ARM map), linear.
    DataTexture,
    /// An HDR environment (`.hdr`), at most 1024 texels wide.
    Environment,
}

/// A loaded asset.
#[derive(Clone, Debug)]
pub enum Asset {
    /// A model.
    Model(Arc<Model>),
    /// A texture.
    Texture(Arc<MeshTexture>),
    /// An environment.
    Environment(Arc<Environment>),
}

/// A request's state.
#[derive(Clone, Debug)]
pub enum Load {
    /// Still loading.
    Loading,
    /// Done.
    Ready(Asset),
    /// Failed, and why.
    Failed(String),
}

/// A requested asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Handle(u32);

type Job = (u32, PathBuf, Kind);

/// The background loader and its cache.
pub struct Assets {
    root: PathBuf,
    jobs: Option<Sender<Job>>,
    done: Receiver<(u32, Load)>,
    workers: Vec<JoinHandle<()>>,
    by_key: HashMap<(PathBuf, Kind), Handle>,
    state: Vec<Load>,
}

fn load(path: &Path, kind: Kind) -> Load {
    let read = || std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()));
    let r = match kind {
        Kind::Model => Model::load(path).map(|m| Asset::Model(Arc::new(m))),
        Kind::Texture => read()
            .and_then(|b| decode_image(&b, ColorSpace::Srgb))
            .map(Asset::Texture),
        Kind::DataTexture => read()
            .and_then(|b| decode_image(&b, ColorSpace::Linear))
            .map(Asset::Texture),
        Kind::Environment => read()
            .and_then(|b| Environment::from_hdr(&b, 1024))
            .map(Asset::Environment),
    };
    match r {
        Ok(a) => Load::Ready(a),
        Err(e) => Load::Failed(e),
    }
}

impl Assets {
    /// A loader for files under `root`, on `threads` workers (at least one).
    pub fn new(root: impl Into<PathBuf>, threads: usize) -> Assets {
        let (jobs, rx) = channel::<Job>();
        let (tx, done) = channel();
        let rx = Arc::new(Mutex::new(rx));
        let workers = (0..threads.max(1))
            .map(|_| {
                let rx = rx.clone();
                let tx = tx.clone();
                std::thread::spawn(move || {
                    loop {
                        let job = rx.lock().map(|r| r.recv());
                        let Ok(Ok((id, path, kind))) = job else {
                            return;
                        };
                        // a panic in a decoder becomes a failed load, not a lost worker
                        let out =
                            std::panic::catch_unwind(|| load(&path, kind)).unwrap_or_else(|_| {
                                Load::Failed(format!("{}: the decoder panicked", path.display()))
                            });
                        if tx.send((id, out)).is_err() {
                            return;
                        }
                    }
                })
            })
            .collect();
        Assets {
            root: root.into(),
            jobs: Some(jobs),
            done,
            workers,
            by_key: HashMap::new(),
            state: Vec::new(),
        }
    }

    /// Ask for `path` (relative to the root) as `kind`.
    pub fn request(&mut self, path: impl AsRef<Path>, kind: Kind) -> Handle {
        let full = self.root.join(path.as_ref());
        if let Some(h) = self.by_key.get(&(full.clone(), kind)) {
            return *h;
        }
        let h = Handle(self.state.len() as u32);
        self.state.push(Load::Loading);
        self.by_key.insert((full.clone(), kind), h);
        let sent = self
            .jobs
            .as_ref()
            .is_some_and(|j| j.send((h.0, full, kind)).is_ok());
        if !sent {
            self.state[h.0 as usize] = Load::Failed("the loader has stopped".into());
        }
        h
    }

    /// Collect finished loads. Returns how many finished.
    pub fn poll(&mut self) -> usize {
        let mut n = 0;
        while let Ok((id, l)) = self.done.try_recv() {
            if let Some(s) = self.state.get_mut(id as usize) {
                *s = l;
                n += 1;
            }
        }
        n
    }

    /// Wait (polling) until nothing is loading or `timeout` passes. Returns whether
    /// everything finished.
    pub fn wait(&mut self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        loop {
            self.poll();
            if self.pending() == 0 {
                return true;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            if let Ok((id, l)) = self.done.recv_timeout(left.min(Duration::from_millis(50)))
                && let Some(s) = self.state.get_mut(id as usize)
            {
                *s = l;
            }
        }
    }

    /// Requests still loading.
    pub fn pending(&self) -> usize {
        self.state
            .iter()
            .filter(|s| matches!(s, Load::Loading))
            .count()
    }

    /// A request's state.
    pub fn get(&self, h: Handle) -> &Load {
        self.state.get(h.0 as usize).unwrap_or(&Load::Loading)
    }

    /// The model, once ready.
    pub fn model(&self, h: Handle) -> Option<&Arc<Model>> {
        match self.get(h) {
            Load::Ready(Asset::Model(m)) => Some(m),
            _ => None,
        }
    }

    /// The texture, once ready.
    pub fn texture(&self, h: Handle) -> Option<&Arc<MeshTexture>> {
        match self.get(h) {
            Load::Ready(Asset::Texture(t)) => Some(t),
            _ => None,
        }
    }

    /// The environment, once ready.
    pub fn environment(&self, h: Handle) -> Option<&Arc<Environment>> {
        match self.get(h) {
            Load::Ready(Asset::Environment(e)) => Some(e),
            _ => None,
        }
    }

    /// Why a request failed.
    pub fn error(&self, h: Handle) -> Option<&str> {
        match self.get(h) {
            Load::Failed(e) => Some(e),
            _ => None,
        }
    }

    /// Drop a cached asset (a later request loads it again).
    pub fn forget(&mut self, h: Handle) {
        self.by_key.retain(|_, v| *v != h);
        if let Some(s) = self.state.get_mut(h.0 as usize)
            && !matches!(s, Load::Loading)
        {
            *s = Load::Failed("forgotten".into());
        }
    }
}

impl Drop for Assets {
    fn drop(&mut self) {
        // closing the job channel ends the workers once they finish what they hold
        self.jobs = None;
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}
