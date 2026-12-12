//! Bounded caches for script-switched vehicle pictures.
use super::*;

const KEEP_PICTURES: usize = 32;
const KEEP_BYTES: u64 = 16 * 1024 * 1024;

type ReadPicture = Option<(Arc<omsi_texture::TextureData>, bool)>;

/// The pictures a worker reads for `load_picture` (see [`FreeTex::picture_at_hand`]), by path:
/// None while it reads, then what `get_gpu_fast` would have given (None: unreadable).
static READ_AHEAD: std::sync::Mutex<Option<ReadAhead>> = std::sync::Mutex::new(None);
type ReadAhead = std::collections::HashMap<PathBuf, Option<ReadPicture>>;

/// Pictures read on the spot after all (`FreeTex::read_pictures_at_once`).
static AT_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn read_ahead() -> std::sync::MutexGuard<'static, Option<ReadAhead>> {
    READ_AHEAD.lock().unwrap_or_else(|e| e.into_inner())
}

impl FreeTex {
    /// Whether `load_picture(path)` can go ahead without reading the file in this frame: the
    /// picture is on the GPU already or a worker has read it. Else a worker is set to read
    /// it. An O530's 32 roller-blind and advertisement pictures, read when the bus came into
    /// view, held that frame 80-100 ms (600 ms with the files not in the system's cache).
    pub fn picture_at_hand(&self, path: &Path) -> bool {
        if AT_ONCE.load(std::sync::atomic::Ordering::Relaxed)
            || self.shared.lock().contains_key(path)
        {
            return true;
        }
        let mut g = read_ahead();
        let map = g.get_or_insert_with(Default::default);
        match map.get(path) {
            Some(read) => read.is_some(),
            None => {
                map.insert(path.to_path_buf(), None);
                drop(g);
                let path = path.to_path_buf();
                rayon::spawn(move || {
                    let read = match omsi_texture::gpu::load_gpu_fast(&path) {
                        Ok((t, worth)) => Some((Arc::new(t), worth)),
                        Err(e) => {
                            log::warn!("{e}");
                            None
                        }
                    };
                    read_ahead()
                        .get_or_insert_with(Default::default)
                        .insert(path, Some(read));
                });
                false
            }
        }
    }

    /// Read the pictures in the frame that asks for them, as before `picture_at_hand`: for
    /// offscreen shots, whose one frame must show the displays.
    pub fn read_pictures_at_once(on: bool) {
        AT_ONCE.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn load_picture(
        &mut self,
        renderer: &Renderer,
        scene: &mut Scene,
        path: PathBuf,
    ) -> Option<TextureId> {
        let mut player = self.player_textures.lock();
        let mut shared = self.shared.lock();
        let max_dimension = renderer.device.limits().max_texture_dimension_2d;
        let id = if let Some(e) = shared.get_mut(&path) {
            e.1 += 1;
            if self.reloads.snapshot(e.0).is_none() {
                if let Some((data, _)) = self.textures.get_gpu_fast(&path) {
                    self.reloads.remember(e.0, data);
                }
            }
            e.0
        } else {
            let ahead = read_ahead()
                .as_mut()
                .and_then(|m| m.remove(&path))
                .flatten();
            let (img, worth) = match ahead {
                Some(read) => read?,
                None => self.textures.get_gpu_fast(&path)?,
            };
            let id = if let Some(id) = self.spare.pop() {
                renderer.replace_texture(scene, id, &img);
                id
            } else {
                renderer.add_texture_data(scene, &img)
            };
            self.reloads.remember(id, img.clone());
            if worth {
                self.wants_upgrade.lock().push(path.clone());
            }
            attach_pbr(renderer, scene, &path, id);
            shared.insert(path.clone(), (id, 1));
            id
        };
        if self.is_player {
            player.insert(path.clone());
        }
        self.reloads
            .watch(path.clone(), id, &self.shared, max_dimension);
        self.held.push(path);
        Some(id)
    }

    fn over_limit(&self, scene: &Scene) -> bool {
        self.pictures.len() > KEEP_PICTURES || {
            let current_bytes = self.image.map(|id| scene.texture_bytes_of(id)).unwrap_or(0);
            let keep_bytes = KEEP_BYTES.max(current_bytes.saturating_mul(2));
            let shared = self.shared.lock();
            self.held
                .iter()
                .filter_map(|p| shared.get(p))
                .map(|(id, _)| scene.texture_bytes_of(*id))
                .sum::<u64>()
                > keep_bytes
        }
    }

    fn trim(&mut self, renderer: &Renderer, scene: &mut Scene, materials: &[MaterialId]) {
        let mut player = self.player_textures.lock();
        let mut shared = self.shared.lock();
        let keep = |id| {
            self.image == Some(id)
                || materials
                    .iter()
                    .any(|m| scene.materials.get(*m).is_some_and(|m| m.uses_texture(id)))
        };
        self.pictures
            .retain(|name, id| self.current.as_ref() == Some(name) || id.is_some_and(&keep));
        let mut gone = Vec::new();
        self.held.retain(|path| {
            let Some(e) = shared.get_mut(path) else {
                return false;
            };
            if keep(e.0) {
                return true;
            }
            e.1 = e.1.saturating_sub(1);
            if e.1 == 0 {
                gone.push(e.0);
                shared.remove(path);
                self.textures.release(path);
                player.remove(path);
            }
            false
        });
        for id in gone {
            self.reloads.forget(id);
            renderer.free_texture(scene, id);
            self.spare.push(id);
        }
    }
}

impl VariantSlot {
    pub fn trim_free_textures(&mut self, renderer: &Renderer, scene: &mut Scene) {
        if self.free_built.len() <= KEEP_PICTURES && !self.free.iter().any(|f| f.over_limit(scene))
        {
            return;
        }
        let shown = |b: &FreeBuilt| {
            b.materials()
                .any(|m| m == self.base || m == self.item || self.more.contains(&m))
        };
        let mut materials: Vec<_> = self
            .free_built
            .values()
            .filter(|b| shown(b))
            .flat_map(FreeBuilt::materials)
            .collect();
        materials.extend([self.base, self.item]);
        materials.extend(&self.more);
        self.free_built.retain(|_, b| {
            if shown(b) {
                return true;
            }
            for m in b.materials().filter(|m| !materials.contains(m)) {
                renderer.free_material(scene, m);
            }
            false
        });
        // Drop materials before their old pictures; bind groups otherwise keep the pixels alive.
        for f in &mut self.free {
            f.trim(renderer, scene, &materials);
        }
    }
}

#[cfg(test)]
#[path = "vehicle_freetex_tests.rs"]
mod tests;

impl World {
    /// Cache state and reload ownership shared by free textures in this world: one
    /// `[matl_freetex]` of a vehicle slot, standing in for `key` (`diffuse`: the slot's own
    /// texture), on the halves its bits name (see `free_texture_defs`).
    pub(super) fn free_texture_slot(
        &self,
        var: String,
        key: Option<TextureId>,
        diffuse: bool,
        halves: u32,
        dirs: &[PathBuf],
    ) -> FreeTex {
        FreeTex {
            player_textures: self.player_textures.clone(),
            is_player: false,
            remote: None,
            remote_key: String::new(),
            image: None,
            reloads: self.freetex_reloads.clone(),
            var,
            diffuse,
            key,
            halves,
            dirs: dirs.to_vec(),
            textures: self.textures.clone(),
            pictures: HashMap::new(),
            spare: Vec::new(),
            current: None,
            shared: self.vehicle_textures.clone(),
            held: Vec::new(),
            wants_upgrade: self.freetex_upgrades.clone(),
        }
    }
}
