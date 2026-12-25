//! Virtual file system that behaves like the original game.
//!
//! Emergency 4 loads one mod at a time. A mod folder (`Mods/<name>/`) has the
//! same layout as `Data/`, and every file in it replaces the base game file
//! with the same path. Scripts and prototypes refer to files as
//! `mod:Prototypes/Vehicles/...`, which means "look in the active mod first,
//! then in the base game".
//!
//! Windows paths are case-insensitive and mods rely on that (`Models/x.V3O`
//! vs `models/x.v3o`), so all lookups here are case-insensitive too.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use oe_formats::e4mod::{unpack, Package};
use oe_formats::modinfo::ModInfo;
use thiserror::Error;
use walkdir::WalkDir;

#[derive(Debug, Error)]
pub enum VfsError {
    #[error("file not found: {0}")]
    NotFound(String),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{path}: {source}")]
    Unpack {
        path: PathBuf,
        source: oe_formats::packed::PackedError,
    },
    #[error("{path}: {source}")]
    Package {
        path: PathBuf,
        source: oe_formats::e4mod::PackageError,
    },
    #[error("no Data folder found in {0}")]
    NoDataFolder(PathBuf),
    #[error("{0} is not a mod folder (no e4mod.info, Prototypes, Models, … inside)")]
    NotAMod(PathBuf),
    #[error("a mod folder named \"{0}\" is already installed")]
    AlreadyInstalled(String),
}

/// One folder that contributes files (the base `Data/` folder or a mod).
#[derive(Debug)]
struct Layer {
    name: String,
    root: PathBuf,
    /// normalized relative path -> real path on disk
    files: HashMap<String, PathBuf>,
}

impl Layer {
    fn scan(name: &str, root: &Path) -> Layer {
        let mut files = HashMap::new();
        for entry in WalkDir::new(root).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_file() {
                continue;
            }
            if let Ok(rel) = entry.path().strip_prefix(root) {
                files.insert(
                    normalize(&rel.to_string_lossy()),
                    entry.path().to_path_buf(),
                );
            }
        }
        Layer {
            name: name.to_string(),
            root: root.to_path_buf(),
            files,
        }
    }
}

/// Normalize a game path: strip `mod:`, use `/`, lower-case, no leading `/`.
pub fn normalize(path: &str) -> String {
    let p = path.trim();
    let p = match p.get(..4) {
        Some(prefix) if prefix.eq_ignore_ascii_case("mod:") => &p[4..],
        _ if p.get(..5).is_some_and(|b| b.eq_ignore_ascii_case("base:")) => &p[5..],
        _ => p,
    };
    let mut out = p.replace('\\', "/").to_lowercase();
    while let Some(rest) = out.strip_prefix("./").or_else(|| out.strip_prefix('/')) {
        out = rest.to_string();
    }
    out
}

/// Where a resolved file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin<'a> {
    Base,
    Mod(&'a str),
}

#[derive(Debug)]
pub struct Vfs {
    /// Highest priority first: the active mod, then `Data/`.
    layers: Vec<Layer>,
}

impl Vfs {
    /// File system with only the base game data.
    pub fn new(data_dir: impl AsRef<Path>) -> Vfs {
        Vfs {
            layers: vec![Layer::scan("Data", data_dir.as_ref())],
        }
    }

    /// Put a mod folder on top of everything loaded so far.
    pub fn push_mod(&mut self, name: &str, mod_dir: impl AsRef<Path>) {
        self.layers.insert(0, Layer::scan(name, mod_dir.as_ref()));
    }

    /// Find the real path of a game file.
    pub fn resolve(&self, path: &str) -> Option<&Path> {
        self.resolve_with_origin(path)
            .map(|(p, _)| p)
            .or_else(|| self.moved_prototype(path))
    }

    /// Mods sometimes name a prototype in a folder it is not in (any more):
    /// the one of the same kind and name will be meant.
    fn moved_prototype(&self, path: &str) -> Option<&Path> {
        let key = normalize(path);
        let mut parts = key.splitn(3, '/');
        let (top, kind) = (parts.next()?, parts.next()?);
        let name = key.rsplit('/').next()?;
        if top != "prototypes" || !name.ends_with(".e4p") {
            return None;
        }
        let place = format!("{top}/{kind}/");
        let end = format!("/{name}");
        self.layers.iter().find_map(|l| {
            l.files
                .iter()
                .filter(|(k, _)| k.starts_with(&place) && k.ends_with(&end))
                .min_by_key(|(k, _)| *k)
                .map(|(_, p)| p.as_path())
        })
    }

    pub fn resolve_with_origin(&self, path: &str) -> Option<(&Path, Origin<'_>)> {
        let key = normalize(path);
        let last = self.layers.len() - 1;
        self.layers.iter().enumerate().find_map(|(i, layer)| {
            layer.files.get(&key).map(|p| {
                let origin = if i == last {
                    Origin::Base
                } else {
                    Origin::Mod(&layer.name)
                };
                (p.as_path(), origin)
            })
        })
    }

    pub fn exists(&self, path: &str) -> bool {
        self.resolve(path).is_some()
    }

    /// Read a file exactly as stored on disk.
    pub fn read_raw(&self, path: &str) -> Result<Vec<u8>, VfsError> {
        let real = self
            .resolve(path)
            .ok_or_else(|| VfsError::NotFound(path.to_string()))?;
        fs::read(real).map_err(|source| VfsError::Io {
            path: real.to_path_buf(),
            source,
        })
    }

    /// Read a file, unpacking it if it is a packed file.
    pub fn read(&self, path: &str) -> Result<Vec<u8>, VfsError> {
        let data = self.read_raw(path)?;
        oe_formats::unpack_if_packed(data).map_err(|source| VfsError::Unpack {
            path: self.resolve(path).unwrap().to_path_buf(),
            source,
        })
    }

    /// All visible files (mods hide base files with the same path), sorted.
    /// Keys are normalized paths.
    pub fn files(&self) -> BTreeMap<&str, &Path> {
        let mut out = BTreeMap::new();
        for layer in self.layers.iter().rev() {
            for (k, v) in &layer.files {
                out.insert(k.as_str(), v.as_path());
            }
        }
        out
    }

    /// Visible files with the given extension (without dot, case-insensitive).
    pub fn files_with_extension(&self, ext: &str) -> Vec<(&str, &Path)> {
        let suffix = format!(".{}", ext.to_lowercase());
        self.files()
            .into_iter()
            .filter(|(k, _)| k.ends_with(&suffix))
            .collect()
    }

    /// Names of the loaded layers, highest priority first.
    pub fn layer_names(&self) -> Vec<&str> {
        self.layers.iter().map(|l| l.name.as_str()).collect()
    }

    pub fn layer_roots(&self) -> Vec<&Path> {
        self.layers.iter().map(|l| l.root.as_path()).collect()
    }
}

/// Folders of `Data/` that mods replace files in.
const MOD_FOLDERS: [&str; 13] = [
    "audio",
    "emitters",
    "fonts",
    "lang",
    "maps",
    "models",
    "prototypes",
    "scripts",
    "specs",
    "speech",
    "textures",
    "ui",
    "units",
];

/// Start of the folder name of a mod that is still being copied.
const INSTALLING: &str = ".installing-";

fn is_mod_dir(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            name == "e4mod.info" || (e.path().is_dir() && MOD_FOLDERS.contains(&name.as_str()))
        })
    })
}

/// The mod in `dir`: the folder itself, or the only mod folder directly in
/// it (archives often wrap a mod in one more folder).
fn locate_mod(dir: &Path) -> Option<PathBuf> {
    if is_mod_dir(dir) {
        return Some(dir.to_path_buf());
    }
    let mut inner = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir() && is_mod_dir(p));
    match (inner.next(), inner.next()) {
        (Some(p), None) => Some(p),
        _ => None,
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), VfsError> {
    let io_error = |path: &Path, source: io::Error| VfsError::Io {
        path: path.to_path_buf(),
        source,
    };
    for entry in WalkDir::new(from) {
        let entry = entry.map_err(|e| {
            let path = e.path().unwrap_or(from).to_path_buf();
            io_error(&path, e.into())
        })?;
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(from) else {
            continue;
        };
        let target = to.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).map_err(|e| io_error(&target, e))?;
        } else if entry.file_type().is_file() {
            fs::copy(path, &target).map_err(|e| io_error(path, e))?;
        }
    }
    Ok(())
}

/// An installed copy of Emergency 4 (e.g. the Steam "EMERGENCY 4 Deluxe" folder).
#[derive(Debug, Clone)]
pub struct GameInstall {
    pub root: PathBuf,
}

#[derive(Debug, Clone)]
pub struct InstalledMod {
    /// Folder name inside `Mods/`.
    pub folder: String,
    pub path: PathBuf,
    pub info: Option<ModInfo>,
}

impl GameInstall {
    pub fn open(root: impl AsRef<Path>) -> Result<GameInstall, VfsError> {
        let root = root.as_ref().to_path_buf();
        if !root.join("Data").is_dir() {
            return Err(VfsError::NoDataFolder(root));
        }
        Ok(GameInstall { root })
    }

    pub fn data_dir(&self) -> PathBuf {
        self.root.join("Data")
    }

    /// Mods installed with the ModInstaller (folders in `Mods/`).
    pub fn mods(&self) -> Vec<InstalledMod> {
        let Ok(entries) = fs::read_dir(self.root.join("Mods")) else {
            return Vec::new();
        };
        let mut mods: Vec<InstalledMod> = entries
            .filter_map(Result::ok)
            .filter(|e| e.path().is_dir())
            .filter(|e| !e.file_name().to_string_lossy().starts_with(INSTALLING))
            .map(|e| {
                let path = e.path();
                let info = fs::read(path.join("e4mod.info"))
                    .ok()
                    .and_then(|d| ModInfo::parse(&d));
                InstalledMod {
                    folder: e.file_name().to_string_lossy().into_owned(),
                    path,
                    info,
                }
            })
            .collect();
        mods.sort_by(|a, b| a.folder.cmp(&b.folder));
        mods
    }

    /// Copy an unpacked mod folder into `Mods/`; returns its folder name.
    /// The mod only shows up once everything is copied, and an installed mod
    /// is never overwritten.
    pub fn install_mod_folder(&self, source: &Path) -> Result<String, VfsError> {
        let not_a_mod = || VfsError::NotAMod(source.to_path_buf());
        let from = locate_mod(source)
            .and_then(|p| p.canonicalize().ok())
            .ok_or_else(not_a_mod)?;
        // the game's own Data folder looks just like a mod
        if self.data_dir().canonicalize().is_ok_and(|d| d == from) {
            return Err(not_a_mod());
        }
        let name = from
            .file_name()
            .ok_or_else(not_a_mod)?
            .to_string_lossy()
            .into_owned();
        self.put_in_place(name, |to| copy_dir(&from, to))
    }

    /// Unpack an `.e4mod` package into `Mods/`; returns the folder name.
    /// `progress` hears how much is done, from 0 to 1.
    pub fn install_mod_package(
        &self,
        source: &Path,
        progress: &mut dyn FnMut(f32),
    ) -> Result<String, VfsError> {
        let wrong = |e| VfsError::Package {
            path: source.to_path_buf(),
            source: e,
        };
        let file = fs::File::open(source).map_err(|e| wrong(e.into()))?;
        let mut file = io::BufReader::new(file);
        let package = Package::read(&mut file).map_err(wrong)?;
        let all = package.size().max(1);
        self.put_in_place(package.name.clone(), |to| {
            let io_error = |path: &Path, source: io::Error| VfsError::Io {
                path: path.to_path_buf(),
                source,
            };
            fs::create_dir_all(to).map_err(|e| io_error(to, e))?;
            for folder in &package.folders {
                let path = to.join(folder.iter().collect::<PathBuf>());
                fs::create_dir_all(&path).map_err(|e| io_error(&path, e))?;
            }
            let mut done = 0;
            for f in &package.files {
                let path = to.join(f.path.iter().collect::<PathBuf>());
                let out = fs::File::create(&path).map_err(|e| io_error(&path, e))?;
                let mut out = io::BufWriter::new(out);
                unpack(&mut file, f, &mut out).map_err(wrong)?;
                // a full disk may only show here
                out.into_inner()
                    .map_err(|e| io_error(&path, e.into_error()))?;
                done += f.size as u64;
                progress(done as f32 / all as f32);
            }
            Ok(())
        })
    }

    /// An `.e4mod` package or an unpacked folder.
    pub fn install_mod(
        &self,
        source: &Path,
        progress: &mut dyn FnMut(f32),
    ) -> Result<String, VfsError> {
        match source.is_file() {
            true => self.install_mod_package(source, progress),
            false => self.install_mod_folder(source),
        }
    }

    /// Let `fill` make the folder of the mod `name`, under another name until
    /// it is complete.
    fn put_in_place(
        &self,
        name: String,
        fill: impl FnOnce(&Path) -> Result<(), VfsError>,
    ) -> Result<String, VfsError> {
        let mods = self.root.join("Mods");
        let target = mods.join(&name);
        if target.exists() {
            return Err(VfsError::AlreadyInstalled(name));
        }
        let partial = mods.join(format!("{INSTALLING}{name}"));
        // left behind when an earlier copy was interrupted
        let _ = fs::remove_dir_all(&partial);
        let result = fill(&partial).and_then(|()| {
            fs::rename(&partial, &target).map_err(|source| VfsError::Io {
                path: target.clone(),
                source,
            })
        });
        if result.is_err() {
            let _ = fs::remove_dir_all(&partial);
        }
        result.map(|()| name)
    }

    /// Find a mod by folder name or e4mod.info name. An exact match wins;
    /// otherwise a unique partial match ("egmond") is accepted.
    pub fn find_mod(&self, name: &str) -> Option<InstalledMod> {
        let simplify = |s: &str| -> String {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect()
        };
        let wanted = simplify(name);
        let names = |m: &InstalledMod| -> Vec<String> {
            let mut v = vec![simplify(&m.folder)];
            if let Some(i) = &m.info {
                v.push(simplify(&i.name));
            }
            v
        };
        let mods = self.mods();
        if let Some(m) = mods.iter().find(|m| names(m).contains(&wanted)) {
            return Some(m.clone());
        }
        let mut partial = mods
            .into_iter()
            .filter(|m| names(m).iter().any(|n| n.contains(&wanted)));
        match (partial.next(), partial.next()) {
            (Some(m), None) => Some(m),
            _ => None,
        }
    }

    /// File system for the base game, optionally with one mod active,
    /// exactly like the game does it.
    pub fn vfs(&self, active_mod: Option<&InstalledMod>) -> Vfs {
        let mut vfs = Vfs::new(self.data_dir());
        if let Some(m) = active_mod {
            vfs.push_mod(&m.folder, &m.path);
        }
        vfs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, data: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn temp_game() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oe-vfs-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        write(&dir.join("Data/Models/Vehicles/Ambulance/itw.V3O"), b"base");
        write(&dir.join("Data/Specs/campaign.xml"), b"<x/>");
        write(
            &dir.join("Data/Scripts/packed.pscript"),
            &oe_formats::pack(b"namespace x {}"),
        );
        write(
            &dir.join("Mods/My Mod/models/vehicles/ambulance/ITW.v3o"),
            b"mod",
        );
        write(&dir.join("Mods/My Mod/Prototypes/new.e4p"), b"new");
        dir
    }

    #[test]
    fn normalizes_paths() {
        assert_eq!(
            normalize("mod:Prototypes\\Vehicles/A.e4p"),
            "prototypes/vehicles/a.e4p"
        );
        assert_eq!(normalize("MOD:/Models/x.V3O"), "models/x.v3o");
        assert_eq!(normalize("./Specs/a.xml"), "specs/a.xml");
    }

    #[test]
    fn installs_mod_folders() {
        let root = temp_game();
        let game = GameInstall::open(&root).unwrap();
        let source = root.join("download");
        write(&source.join("New Mod/PROTOTYPES/a/b.e4p"), b"b");
        write(&source.join("New Mod/readme.txt"), b"hi");

        // a wrapper folder around the mod is fine
        assert_eq!(game.install_mod_folder(&source).unwrap(), "New Mod");
        let m = game.find_mod("New Mod").unwrap();
        assert_eq!(
            game.vfs(Some(&m)).read("mod:Prototypes/a/b.e4p").unwrap(),
            b"b"
        );
        assert_eq!(game.mods().len(), 2);

        // never overwrites, and refuses what is not a mod
        assert!(matches!(
            game.install_mod_folder(&source.join("New Mod")),
            Err(VfsError::AlreadyInstalled(_))
        ));
        write(&root.join("photos/a.jpg"), b"");
        for dir in ["photos", "Data", ""] {
            assert!(matches!(
                game.install_mod_folder(&root.join(dir)),
                Err(VfsError::NotAMod(_))
            ));
        }

        // a copy that was cut off is not listed
        write(&root.join("Mods/.installing-Half/Models/x.v3o"), b"");
        assert_eq!(game.mods().len(), 2);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_broken_package_leaves_nothing_behind() {
        let root = temp_game();
        let game = GameInstall::open(&root).unwrap();
        // a file of ten bytes that are not there
        let mut b = b"E4MP\x00\x01\x01\x00\x00\x04\0\0\0New\0".to_vec();
        b.extend(b"\0\0\0\0\x01\0\0\0\x02\0\0\0a\0\xff\0\0\0\x0a\0\0\0");
        write(&root.join("new.e4mod"), &b);
        let r = game.install_mod(&root.join("new.e4mod"), &mut |_| ());
        assert!(matches!(r, Err(VfsError::Package { .. })));
        assert_eq!(fs::read_dir(root.join("Mods")).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mod_overrides_base_case_insensitively() {
        let root = temp_game();
        let game = GameInstall::open(&root).unwrap();
        let m = game.find_mod("my mod").unwrap();
        assert_eq!(game.find_mod("MyMod").unwrap().folder, "My Mod");
        assert_eq!(game.find_mod("mod").unwrap().folder, "My Mod");
        assert!(game.find_mod("other").is_none());

        let base = game.vfs(None);
        assert_eq!(
            base.read("mod:Models/Vehicles/Ambulance/itw.V3O").unwrap(),
            b"base"
        );
        assert!(!base.exists("mod:Prototypes/new.e4p"));

        let modded = game.vfs(Some(&m));
        let (_, origin) = modded
            .resolve_with_origin("mod:Models/Vehicles/Ambulance/itw.V3O")
            .unwrap();
        assert_eq!(origin, Origin::Mod("My Mod"));
        assert_eq!(
            modded.read("Models/Vehicles/Ambulance/itw.v3o").unwrap(),
            b"mod"
        );
        assert_eq!(modded.read("mod:Prototypes/new.e4p").unwrap(), b"new");
        // files the mod doesn't touch still come from the base game
        assert_eq!(modded.read("mod:Specs/campaign.xml").unwrap(), b"<x/>");
        // packed files are unpacked transparently
        assert_eq!(
            modded.read("Scripts/packed.pscript").unwrap(),
            b"namespace x {}"
        );
        // overridden file is only listed once
        assert_eq!(modded.files_with_extension("V3O").len(), 1);

        fs::remove_dir_all(root).unwrap();
    }
}
