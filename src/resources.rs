//! Local resource path discovery for Prism Launcher and user-selected folders.
//!
//! Put one directory per line in `resource_paths.txt` beside the executable.
//! Lines beginning with # are comments. Paths may be absolute or relative to
//! the executable directory. This module only discovers folders; asset parsing
//! and Direct3D texture upload are handled by later resource-loading stages.

use std::{
    collections::HashSet,
    env,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct ResourcePaths {
    /// Configuration file that users can edit to add/remove resource folders.
    pub config_file: PathBuf,
    /// Existing resource directories, in priority order.
    pub directories: Vec<PathBuf>,
    /// Detected Prism Launcher data directory, when present.
    pub prism_root: Option<PathBuf>,
}

fn executable_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn add_if_dir(out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, path: PathBuf) {
    if !path.is_dir() {
        return;
    }
    let normalized = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    if seen.insert(normalized.clone()) {
        out.push(normalized);
    }
}

/// Finds the standard Windows Prism Launcher data directory.
pub fn detect_prism_root() -> Option<PathBuf> {
    let appdata = env::var_os("APPDATA").map(PathBuf::from)?;
    let candidates = [
        appdata.join("PrismLauncher"),
        appdata.join("prismlauncher"),
    ];
    candidates.into_iter().find(|p| p.is_dir())
}

/// Loads paths from resource_paths.txt and appends automatically discovered
/// Prism resource-pack directories. User entries have the highest priority.
pub fn load_resource_paths() -> ResourcePaths {
    let base = executable_dir();
    let config_file = base.join("resource_paths.txt");
    let prism_root = detect_prism_root();
    let mut directories = Vec::new();
    let mut seen = HashSet::new();

    if let Ok(contents) = fs::read_to_string(&config_file) {
        for raw in contents.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let path = PathBuf::from(line);
            let path = if path.is_absolute() { path } else { base.join(path) };
            add_if_dir(&mut directories, &mut seen, path);
        }
    }

    if let Some(root) = &prism_root {
        // Prism stores instances under instances/<instance>/.minecraft.
        let instances = root.join("instances");
        if let Ok(entries) = fs::read_dir(instances) {
            let mut instance_dirs: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            instance_dirs.sort();
            for instance in instance_dirs {
                let minecraft = instance.join(".minecraft");
                add_if_dir(&mut directories, &mut seen, minecraft.join("resourcepacks"));
                add_if_dir(&mut directories, &mut seen, minecraft.join("assets"));
            }
        }

        // Shared Prism asset store. Vanilla assets may be indexed/hash-based;
        // this path is exposed for the future asset-index resolver.
        add_if_dir(&mut directories, &mut seen, root.join("assets"));
    }

    // Optional conventional folder beside the executable.
    add_if_dir(&mut directories, &mut seen, base.join("assets").join("resourcepacks"));
    add_if_dir(&mut directories, &mut seen, base.join("assets"));

    ResourcePaths { config_file, directories, prism_root }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_does_not_panic_when_prism_is_not_installed() {
        let paths = load_resource_paths();
        assert!(paths.config_file.is_absolute());
    }
}

use serde::Deserialize;
use std::io::Read;

#[derive(Deserialize)]
struct AssetIndex { objects: std::collections::BTreeMap<String, AssetObject> }
#[derive(Deserialize)]
struct AssetObject { hash: String }

#[derive(Debug, Clone, Copy, Default)]
pub struct ResourceStats { pub vanilla_objects: usize, pub pack_roots: usize, pub zip_packs: usize }

/// Resolves logical Minecraft paths against loose packs, ZIP packs and vanilla asset objects.
#[derive(Debug, Default)]
pub struct ResourceManager {
    pack_roots: Vec<PathBuf>,
    zip_packs: Vec<PathBuf>,
    vanilla: std::collections::BTreeMap<String, PathBuf>,
}
impl ResourceManager {
    pub fn load(paths: &ResourcePaths) -> Self {
        let mut out = Self::default();
        let mut seen_zip = HashSet::new();
        let mut asset_roots = Vec::new();
        for root in &paths.directories {
            if root.file_name().and_then(|s| s.to_str()) == Some("resourcepacks") {
                out.pack_roots.push(root.clone());
                if let Ok(entries) = fs::read_dir(root) {
                    let mut entries: Vec<_> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
                    entries.sort();
                    for p in entries {
                        if p.is_dir() { out.pack_roots.push(p); }
                        else if p.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("zip")).unwrap_or(false)
                            && seen_zip.insert(p.clone()) { out.zip_packs.push(p); }
                    }
                }
            } else if root.join("indexes").is_dir() { asset_roots.push(root.clone()); }
        }
        asset_roots.sort(); asset_roots.dedup();
        for assets in asset_roots {
            let Ok(entries) = fs::read_dir(assets.join("indexes")) else { continue; };
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) != Some("json") { continue; }
                let Ok(bytes) = fs::read(&path) else { continue; };
                let Ok(index) = serde_json::from_slice::<AssetIndex>(&bytes) else { continue; };
                for (logical, item) in index.objects {
                    if item.hash.len() < 2 { continue; }
                    let object = assets.join("objects").join(&item.hash[..2]).join(&item.hash);
                    if object.is_file() { out.vanilla.entry(format!("assets/{logical}")).or_insert(object); }
                }
            }
        }
        out
    }
    pub fn stats(&self) -> ResourceStats {
        ResourceStats { vanilla_objects: self.vanilla.len(), pack_roots: self.pack_roots.len(), zip_packs: self.zip_packs.len() }
    }
    /// Example logical path: assets/minecraft/textures/block/stone.png
    pub fn read(&self, logical: &str) -> Result<Vec<u8>, String> {
        let logical = logical.trim_start_matches('/').replace('\\', "/");
        for root in &self.pack_roots {
            let direct = root.join(&logical);
            let nested = logical.strip_prefix("assets/").map(|p| root.join("assets").join(p));
            for path in std::iter::once(direct).chain(nested) {
                if path.is_file() { return fs::read(&path).map_err(|e| format!("{}: {e}", path.display())); }
            }
        }
        for path in &self.zip_packs {
            let Ok(file) = fs::File::open(path) else { continue; };
            let Ok(mut archive) = zip::ZipArchive::new(file) else { continue; };
            if let Ok(mut entry) = archive.by_name(&logical) {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
                return Ok(bytes);
            };
        }
        let path = self.vanilla.get(&logical).ok_or_else(|| format!("resource not found: {logical}"))?;
        fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
    }
    pub fn read_json(&self, logical: &str) -> Result<serde_json::Value, String> {
        serde_json::from_slice(&self.read(logical)?).map_err(|e| format!("{logical}: {e}"))
    }
    pub fn load_png(&self, logical: &str) -> Result<image::RgbaImage, String> {
        image::load_from_memory_with_format(&self.read(logical)?, image::ImageFormat::Png)
            .map(|img| img.to_rgba8()).map_err(|e| format!("{logical}: {e}"))
    }
}
