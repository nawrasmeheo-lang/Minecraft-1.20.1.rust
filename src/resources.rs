//! Minecraft resource discovery and logical resource resolution.
//! Priority: explicitly configured packs (top first), discovered packs, vanilla assets.
use serde::Deserialize;
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    io::Read,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Clone)]
pub struct ResourcePaths {
    pub config_file: PathBuf,
    pub directories: Vec<PathBuf>,
    pub prism_root: Option<PathBuf>,
    pub instance_root: Option<PathBuf>,
    pub minecraft_dir: Option<PathBuf>,
    /// Official Minecraft client JAR for the selected instance/version.
    pub client_jar: Option<PathBuf>,
    pub assets_root: Option<PathBuf>,
    pub version: Option<String>,
    pub asset_index: Option<String>,
}

fn executable_dir() -> PathBuf {
    env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| env::current_dir().ok()).unwrap_or_else(|| PathBuf::from("."))
}

fn add_resource_path(out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, path: PathBuf) {
    let is_zip = path.is_file() && path.extension().and_then(|x| x.to_str())
        .is_some_and(|x| x.eq_ignore_ascii_case("zip"));
    if !path.is_dir() && !is_zip { return; }
    let normalized = fs::canonicalize(&path).unwrap_or(path);
    if seen.insert(normalized.clone()) { out.push(normalized); }
}

pub fn detect_prism_root() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(appdata) = env::var_os("APPDATA") {
        let appdata = PathBuf::from(appdata);
        candidates.push(appdata.join("PrismLauncher"));
        candidates.push(appdata.join("prismlauncher"));
    }
    if let Some(home) = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        candidates.push(home.join(".local/share/PrismLauncher"));
        candidates.push(home.join("Library/Application Support/PrismLauncher"));
    }
    candidates.into_iter().find(|p| p.is_dir())
}

fn instance_version(instance: &Path) -> Option<String> {
    if let Ok(pack) = fs::read(instance.join("mmc-pack.json")) {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&pack) {
            if let Some(components) = value.get("components").and_then(|v| v.as_array()) {
                for component in components {
                    if component.get("uid").and_then(|v| v.as_str()) == Some("net.minecraft") {
                        if let Some(version) = component.get("version").and_then(|v| v.as_str()) {
                            return Some(version.to_string());
                        }
                    }
                }
            }
        }
    }
    let cfg = fs::read_to_string(instance.join("instance.cfg")).ok()?;
    cfg.lines().find_map(|line| line.strip_prefix("IntendedVersion=")
        .map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
}

fn asset_index_id(mc_dir: &Path, version: &str) -> Option<String> {
    let json_path = mc_dir.join("versions").join(version).join(format!("{version}.json"));
    let bytes = fs::read(json_path).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value.get("assetIndex")?.get("id")?.as_str().map(str::to_string)
}

pub fn load_resource_paths() -> ResourcePaths {
    let base = executable_dir();
    let config_file = base.join("resource_paths.txt");
    let prism_root = detect_prism_root();
    let mut directories = Vec::new();
    let mut seen = HashSet::new();
    if let Ok(contents) = fs::read_to_string(&config_file) {
        for raw in contents.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') { continue; }
            let p = PathBuf::from(line);
            add_resource_path(&mut directories, &mut seen, if p.is_absolute() { p } else { base.join(p) });
        }
    }

    let mut matching = Vec::new();
    if let Some(root) = &prism_root {
        if let Ok(entries) = fs::read_dir(root.join("instances")) {
            for entry in entries.filter_map(Result::ok) {
                let instance = entry.path();
                if !instance.is_dir() { continue; }
                if instance_version(&instance).as_deref() == Some("1.20.1") {
                    matching.push(instance);
                }
            }
        }
    }
    matching.sort();
    let instance_root = matching.into_iter().next();
    let minecraft_dir = instance_root.as_ref().map(|p| {
        let dot = p.join(".minecraft");
        if dot.is_dir() { dot } else { p.clone() }
    });
    let version = instance_root.as_ref().and_then(|p| instance_version(p));
    let client_jar = minecraft_dir.as_ref().and_then(|mc| version.as_deref().map(|v| {
        mc.join("versions").join(v).join(format!("{v}.jar"))
    })).filter(|p| p.is_file());
    let asset_index = minecraft_dir.as_ref().and_then(|p| version.as_deref().and_then(|v| asset_index_id(p, v)));

    if let Some(mc) = &minecraft_dir {
        add_resource_path(&mut directories, &mut seen, mc.join("resourcepacks"));
    }
    if let Some(root) = &prism_root {
        add_resource_path(&mut directories, &mut seen, root.join("assets"));
    }
    add_resource_path(&mut directories, &mut seen, base.join("resourcepacks"));
    add_resource_path(&mut directories, &mut seen, base.join("assets"));

    let assets_root = prism_root.as_ref().map(|p| p.join("assets"))
        .filter(|p| p.join("indexes").is_dir())
        .or_else(|| minecraft_dir.as_ref().map(|p| p.join("assets")).filter(|p| p.join("indexes").is_dir()));
    let asset_index = asset_index.or_else(|| {
        assets_root.as_ref().filter(|p| p.join("indexes/5.json").is_file()).map(|_| "5".to_string())
    });
    ResourcePaths { config_file, directories, prism_root, instance_root, minecraft_dir, client_jar, assets_root, version, asset_index }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ResourceStats {
    pub vanilla_objects: usize,
    pub pack_roots: usize,
    pub zip_packs: usize,
    pub missing_objects: usize,
}

#[derive(Debug, Clone)]
enum PackSource { Directory(PathBuf), Zip(PathBuf) }

#[derive(Debug, Deserialize)]
struct AssetIndex { objects: BTreeMap<String, AssetObject> }
#[derive(Debug, Deserialize)]
struct AssetObject { hash: String, #[allow(dead_code)] size: Option<u64> }

#[derive(Debug)]
pub struct ResourceManager {
    paths: ResourcePaths,
    packs: Vec<PackSource>,
    vanilla: BTreeMap<String, (PathBuf, String)>,
    diagnostics: Vec<String>,
    stamp: Vec<(PathBuf, Option<SystemTime>)>,
}

fn safe_logical(path: &str) -> Result<String, String> {
    let normalized = path.replace('\\', "/");
    let normalized = normalized.trim_start_matches('/');
    if normalized.is_empty() || normalized.split('/').any(|p| p == ".." || p.is_empty()) {
        return Err(format!("Invalid resource path: {path}"));
    }
    let p = Path::new(normalized);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!("Invalid resource path: {path}"));
    }
    Ok(normalized.to_string())
}

fn pack_root(path: &Path) -> bool {
    path.join("pack.mcmeta").is_file() || path.join("assets").is_dir()
}

impl ResourceManager {
    pub fn load(paths: &ResourcePaths) -> Self {
        let mut manager = Self {
            paths: paths.clone(), packs: Vec::new(), vanilla: BTreeMap::new(),
            diagnostics: Vec::new(), stamp: Vec::new(),
        };
        let mut seen = HashSet::new();
        let mut candidates = Vec::new();
        for path in &paths.directories {
            if path.is_file() && path.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("zip")) {
                if seen.insert(path.clone()) { candidates.push(PackSource::Zip(path.clone())); }
            } else if path.is_dir() {
                if pack_root(path) {
                    if seen.insert(path.clone()) { candidates.push(PackSource::Directory(path.clone())); }
                } else if path.file_name().and_then(|s| s.to_str()) == Some("resourcepacks") {
                    let mut entries: Vec<_> = fs::read_dir(path).into_iter().flatten().filter_map(Result::ok).map(|e| e.path()).collect();
                    entries.sort();
                    for item in entries {
                        if item.is_dir() && pack_root(&item) && seen.insert(item.clone()) { candidates.push(PackSource::Directory(item)); }
                        else if item.is_file() && item.extension().and_then(|s| s.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("zip"))
                            && seen.insert(item.clone()) { candidates.push(PackSource::Zip(item)); }
                    }
                }
            }
        }
        // User directory entries and discovered ZIP/folder packs retain their order. First pack wins.
        manager.packs = candidates;
        // The client JAR is a final resource source: enabled resource packs override it.
        // It contains vanilla textures and other assets, but entity model geometry is
        // baked into Java model classes and is not exposed as JSON in this archive.
        if let Some(jar) = &paths.client_jar {
            if jar.is_file() && seen.insert(jar.clone()) {
                manager.packs.push(PackSource::Zip(jar.clone()));
            }
        }

        if let (Some(assets), Some(index_id)) = (&paths.assets_root, &paths.asset_index) {
            let index_path = assets.join("indexes").join(format!("{index_id}.json"));
            match fs::read(&index_path).and_then(|b| serde_json::from_slice::<AssetIndex>(&b)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))) {
                Ok(index) => {
                    for (logical, object) in index.objects {
                        if object.hash.len() != 40 || !object.hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                            manager.diagnostics.push(format!("Invalid SHA-1 in asset index for {logical}"));
                            continue;
                        }
                        let hash = object.hash.to_ascii_lowercase();
                        let file = assets.join("objects").join(&hash[..2]).join(&hash);
                        if file.is_file() {
                            manager.vanilla.insert(format!("assets/{logical}"), (file, hash));
                        } else {
                            manager.diagnostics.push(format!("Missing vanilla asset object: {logical} ({hash})"));
                        }
                    }
                }
                Err(e) => manager.diagnostics.push(format!("Cannot read Minecraft {index_id} asset index at {}: {e}", index_path.display())),
            }
        } else {
            manager.diagnostics.push("Minecraft 1.20.1 instance or its asset index was not detected; vanilla object lookup is unavailable.".into());
        }

        let mut watched = paths.directories.clone();
        watched.push(paths.config_file.clone());
        if let Some(jar) = &paths.client_jar { watched.push(jar.clone()); }
        if let Some(a) = &paths.assets_root { watched.push(a.join("indexes").join(format!("{}.json", paths.asset_index.as_deref().unwrap_or("missing")))); }
        manager.stamp = watched.into_iter().map(|p| {
            let modified = fs::metadata(&p).and_then(|m| m.modified()).ok();
            (p, modified)
        }).collect();
        manager
    }

    pub fn stats(&self) -> ResourceStats {
        ResourceStats {
            vanilla_objects: self.vanilla.len(),
            pack_roots: self.packs.iter().filter(|p| matches!(p, PackSource::Directory(_))).count(),
            zip_packs: self.packs.iter().filter(|p| matches!(p, PackSource::Zip(_))).count(),
            missing_objects: self.diagnostics.iter().filter(|s| s.starts_with("Missing vanilla asset")).count(),
        }
    }
    pub fn diagnostics(&self) -> &[String] { &self.diagnostics }
    pub fn paths(&self) -> &ResourcePaths { &self.paths }

    pub fn read(&self, logical: &str) -> Result<Vec<u8>, String> {
        let logical = safe_logical(logical)?;
        for pack in &self.packs {
            match pack {
                PackSource::Directory(root) => {
                    let file = root.join(&logical);
                    if file.is_file() {
                        return fs::read(&file).map_err(|e| format!("Cannot read resource {logical} from {}: {e}", file.display()));
                    }
                }
                PackSource::Zip(path) => {
                    let file = fs::File::open(path).map_err(|e| format!("Cannot open resource pack {}: {e}", path.display()))?;
                    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Invalid resource pack ZIP {}: {e}", path.display()))?;
                    let result = {
                        match archive.by_name(&logical) {
                            Ok(mut entry) => {
                                let mut bytes = Vec::new();
                                entry.read_to_end(&mut bytes).map(|_| bytes).map_err(|e| e.to_string())
                            }
                            Err(zip::result::ZipError::FileNotFound) => continue,
                            Err(e) => return Err(format!("ZIP lookup failed for {logical} in {}: {e}", path.display())),
                        }
                    };
                    return result.map_err(|e| format!("Cannot read {logical} from {}: {e}", path.display()));
                }
            }
        }
        let (file, expected) = self.vanilla.get(&logical)
            .ok_or_else(|| format!("Missing resource: {logical} (not found in enabled packs or Minecraft 1.20.1 assets)"))?;
        let bytes = fs::read(file).map_err(|e| format!("Cannot read vanilla object {} for {logical}: {e}", file.display()))?;
        let actual = format!("{:x}", Sha1::digest(&bytes));
        if &actual != expected {
            return Err(format!("SHA-1 mismatch for {logical}: expected {expected}, got {actual}"));
        }
        Ok(bytes)
    }

    /// Lists logical resource paths beneath a prefix across enabled packs and vanilla assets.
    /// Results are sorted and deduplicated; resource priority still applies when read() is called.
    pub fn list_resources(&self, prefix: &str) -> Result<Vec<String>, String> {
        let prefix = safe_logical(prefix)?;
        let prefix = if prefix.ends_with('/') { prefix } else { format!("{prefix}/") };
        let mut found = std::collections::BTreeSet::new();
        for pack in &self.packs {
            match pack {
                PackSource::Directory(root) => {
                    let base = root.join(&prefix);
                    if !base.is_dir() { continue; }
                    let mut pending = vec![base];
                    while let Some(dir) = pending.pop() {
                        let entries = fs::read_dir(&dir).map_err(|e| format!("Cannot list {}: {e}", dir.display()))?;
                        for entry in entries {
                            let path = entry.map_err(|e| e.to_string())?.path();
                            if path.is_dir() { pending.push(path); }
                            else if path.is_file() {
                                if let Ok(relative) = path.strip_prefix(root) {
                                    found.insert(relative.to_string_lossy().replace('\\\\', "/"));
                                }
                            }
                        }
                    }
                }
                PackSource::Zip(path) => {
                    let file = fs::File::open(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
                    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Invalid ZIP {}: {e}", path.display()))?;
                    for i in 0..archive.len() {
                        let entry = archive.by_index(i).map_err(|e| e.to_string())?;
                        let name = entry.name();
                        if name.starts_with(&prefix) && !name.ends_with('/') {
                            found.insert(name.to_string());
                        }
                    }
                }
            }
        }
        found.extend(self.vanilla.keys().filter(|p| p.starts_with(&prefix)).cloned());
        Ok(found.into_iter().collect())
    }

    pub fn read_json(&self, logical: &str) -> Result<serde_json::Value, String> {
        serde_json::from_slice(&self.read(logical)?).map_err(|e| format!("Invalid JSON resource {logical}: {e}"))
    }
    pub fn read_mcmeta(&self, logical: &str) -> Result<serde_json::Value, String> {
        let path = if logical.ends_with(".mcmeta") { logical.to_string() } else { format!("{logical}.mcmeta") };
        self.read_json(&path)
    }
    pub fn load_png(&self, logical: &str) -> Result<image::RgbaImage, String> {
        image::load_from_memory_with_format(&self.read(logical)?, image::ImageFormat::Png)
            .map(|img| img.to_rgba8()).map_err(|e| format!("Invalid PNG resource {logical}: {e}"))
    }

    /// Resolves blockstate -> model -> texture variable, following model parents.
    pub fn resolve_block_texture(&self, block: &str, face: &str) -> Result<String, String> {
        let (namespace, name) = block.split_once(':').unwrap_or(("minecraft", block));
        let blockstate = format!("assets/{namespace}/blockstates/{name}.json");
        let state = self.read_json(&blockstate)?;
        let variant = state.get("variants").and_then(|v| v.as_object())
            .and_then(|v| v.values().next());
        let model_name = variant.and_then(|v| v.get("model")).and_then(|v| v.as_str())
            .or_else(|| state.get("multipart").and_then(|v| v.as_array())
                .and_then(|a| a.first()).and_then(|v| v.get("apply"))
                .and_then(|v| if v.is_array() { v.get(0) } else { Some(v) })
                .and_then(|v| v.get("model")).and_then(|v| v.as_str()))
            .ok_or_else(|| format!("No model reference in {blockstate}"))?;
        let mut model_id = model_name.to_string();
        let mut textures = BTreeMap::<String, String>::new();
        for _ in 0..16 {
            let (ns, model_path) = model_id.split_once(':').unwrap_or((namespace, model_id.as_str()));
            let model_path = if model_path.starts_with("block/") || model_path.starts_with("item/") {
                model_path.to_string()
            } else { format!("block/{model_path}") };
            let model_file = format!("assets/{ns}/models/{model_path}.json");
            let model = self.read_json(&model_file)?;
            if let Some(map) = model.get("textures").and_then(|v| v.as_object()) {
                for (key, value) in map {
                    if let Some(value) = value.as_str() { textures.entry(key.clone()).or_insert_with(|| value.to_string()); }
                }
            }
            if let Some(parent) = model.get("parent").and_then(|v| v.as_str()) { model_id = parent.to_string(); }
            else { break; }
        }
        let mut value = textures.get(face).or_else(|| textures.get("all"))
            .or_else(|| textures.get("side")).or_else(|| textures.get("top"))
            .or_else(|| textures.get("texture")).ok_or_else(|| format!("Texture key '{face}' not found for {block}"))?.clone();
        for _ in 0..16 {
            if let Some(key) = value.strip_prefix('#') {
                value = textures.get(key).ok_or_else(|| format!("Unresolved model texture variable #{key} in {block}"))?.clone();
            } else { break; }
        }
        if value.starts_with("minecraft:") || value.contains(':') {
            let (ns, path) = value.split_once(':').unwrap();
            let path = path.strip_prefix("textures/").unwrap_or(&path);
            Ok(format!("assets/{ns}/textures/{path}.png"))
        } else {
            let path = value.strip_prefix("textures/").unwrap_or(&value);
            Ok(format!("assets/{namespace}/textures/{path}.png"))
        }
    }

    pub fn reload(&mut self) {
        *self = Self::load(&self.paths.clone());
    }
    pub fn needs_reload(&self) -> bool {
        self.stamp.iter().any(|(path, old)| {
            let now = fs::metadata(path).and_then(|m| m.modified()).ok();
            &now != old
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_parent_traversal() {
        assert!(safe_logical("assets/minecraft/../../secret").is_err());
        assert_eq!(safe_logical("assets/minecraft/textures/block/stone.png").unwrap(),
            "assets/minecraft/textures/block/stone.png");
    }
    #[test]
    fn sha1_matches_known_vector() {
        let hash = format!("{:x}", Sha1::digest(b"abc"));
        assert_eq!(hash, "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nonce = SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = env::temp_dir().join(format!("voxel_resource_{label}_{}_{}", std::process::id(), nonce));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn test_paths(directories: Vec<PathBuf>) -> ResourcePaths {
        ResourcePaths {
            config_file: PathBuf::new(), directories, prism_root: None, instance_root: None,
            minecraft_dir: None, client_jar: None, assets_root: None, version: Some("1.20.1".into()), asset_index: None,
        }
    }

    #[test]
    fn first_directory_pack_has_highest_priority() {
        let base = temp_dir("priority");
        let high = base.join("high");
        let low = base.join("low");
        for (root, value) in [(&high, "high"), (&low, "low")] {
            fs::create_dir_all(root.join("assets/minecraft")).unwrap();
            fs::write(root.join("pack.mcmeta"), r#"{"pack":{"pack_format":15,"description":"test"}}"#).unwrap();
            fs::write(root.join("assets/minecraft/order.txt"), value).unwrap();
        }
        let manager = ResourceManager::load(&test_paths(vec![high.clone(), low]));
        assert_eq!(manager.read("assets/minecraft/order.txt").unwrap(), b"high");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn reads_zip_resource_pack() {
        use std::io::Write;
        let base = temp_dir("zip");
        let zip_path = base.join("test_pack.zip");
        let file = fs::File::create(&zip_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("assets/minecraft/zip.txt", zip::write::FileOptions::default()).unwrap();
        zip.write_all(b"from zip").unwrap();
        zip.finish().unwrap();
        let manager = ResourceManager::load(&test_paths(vec![zip_path]));
        assert_eq!(manager.read("assets/minecraft/zip.txt").unwrap(), b"from zip");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn resolves_blockstate_model_texture_reference() {
        let base = temp_dir("model");
        fs::create_dir_all(base.join("assets/minecraft/blockstates")).unwrap();
        fs::create_dir_all(base.join("assets/minecraft/models/block")).unwrap();
        fs::write(base.join("pack.mcmeta"), r#"{"pack":{"pack_format":15,"description":"test"}}"#).unwrap();
        fs::write(base.join("assets/minecraft/blockstates/stone.json"),
            r#"{"variants":{"":{"model":"minecraft:block/stone"}}}"#).unwrap();
        fs::write(base.join("assets/minecraft/models/block/stone.json"),
            r##"{"textures":{"all":"minecraft:block/stone"}}"##).unwrap();
        let manager = ResourceManager::load(&test_paths(vec![base.clone()]));
        assert_eq!(manager.resolve_block_texture("minecraft:stone", "all").unwrap(),
            "assets/minecraft/textures/block/stone.png");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn verifies_vanilla_asset_object_sha1() {
        let base = temp_dir("sha1_object");
        let assets = base.join("assets");
        fs::create_dir_all(assets.join("indexes")).unwrap();
        let bytes = b"vanilla-object";
        let hash = format!("{:x}", Sha1::digest(bytes));
        let object = assets.join("objects").join(&hash[..2]).join(&hash);
        fs::create_dir_all(object.parent().unwrap()).unwrap();
        fs::write(&object, bytes).unwrap();
        let index = serde_json::json!({
            "objects": { "minecraft/test.txt": { "hash": hash, "size": bytes.len() } }
        });
        fs::write(assets.join("indexes/5.json"), serde_json::to_vec(&index).unwrap()).unwrap();
        let mut paths = test_paths(Vec::new());
        paths.assets_root = Some(assets);
        paths.asset_index = Some("5".into());
        let manager = ResourceManager::load(&paths);
        assert_eq!(manager.read("assets/minecraft/test.txt").unwrap(), bytes);
        fs::remove_dir_all(base).unwrap();
    }
}
