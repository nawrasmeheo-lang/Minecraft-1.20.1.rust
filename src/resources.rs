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
