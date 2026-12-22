//! Find an Emergency 4 installation on this computer.

use std::path::{Path, PathBuf};

const FOLDER_NAMES: [&str; 4] = [
    "EMERGENCY 4 Deluxe",
    "Emergency 4 Deluxe",
    "EMERGENCY 4",
    "911 First Responders",
];

fn is_game_dir(p: &Path) -> bool {
    p.join("Data").is_dir()
}

/// Steam library folders from `steamapps/libraryfolders.vdf`.
fn steam_libraries(steam_root: &Path) -> Vec<PathBuf> {
    let mut libs = vec![steam_root.to_path_buf()];
    if let Ok(text) =
        std::fs::read_to_string(steam_root.join("steamapps").join("libraryfolders.vdf"))
    {
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("\"path\"") {
                let value = rest.trim().trim_matches('"').replace("\\\\", "\\");
                if !value.is_empty() {
                    libs.push(PathBuf::from(value));
                }
            }
        }
    }
    libs
}

/// Best guess for the game folder, or `None`.
pub fn find_game() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("OE_GAME_DIR") {
        let p = PathBuf::from(dir);
        if is_game_dir(&p) {
            return Some(p);
        }
    }

    let mut steam_roots = vec![
        PathBuf::from(r"C:\Program Files (x86)\Steam"),
        PathBuf::from(r"C:\Program Files\Steam"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        steam_roots.push(home.join(".steam/steam"));
        steam_roots.push(home.join(".local/share/Steam"));
        // macOS
        steam_roots.push(home.join("Library/Application Support/Steam"));
        // a copy fetched with SteamCMD, as the README describes
        for dir in ["EM4", "Downloads/EM4"] {
            let p = home.join(dir);
            if is_game_dir(&p) {
                return Some(p);
            }
        }
    }
    for root in steam_roots.iter().filter(|r| r.is_dir()) {
        for lib in steam_libraries(root) {
            for name in FOLDER_NAMES {
                let p = lib.join("steamapps").join("common").join(name);
                if is_game_dir(&p) {
                    return Some(p);
                }
            }
        }
    }

    for base in [
        r"C:\GOG Games",
        r"C:\Program Files (x86)\GOG Galaxy\Games",
        r"C:\Program Files (x86)\GOG.com",
    ] {
        for name in FOLDER_NAMES {
            let p = Path::new(base).join(name);
            if is_game_dir(&p) {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_library_folders() {
        let dir = std::env::temp_dir().join(format!("oe-detect-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("steamapps")).unwrap();
        std::fs::write(
            dir.join("steamapps/libraryfolders.vdf"),
            "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}\n",
        )
        .unwrap();
        let libs = steam_libraries(&dir);
        assert_eq!(libs[1], PathBuf::from(r"D:\SteamLibrary"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
