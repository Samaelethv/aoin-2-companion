//! Emplacements des données locales : %APPDATA%\aion2-companion\

use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("aion2-companion");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn captures_dir() -> PathBuf {
    let dir = data_dir().join("captures");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn load_json<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    let path = data_dir().join(name);
    match std::fs::read_to_string(&path) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
            // Ne jamais écraser un fichier illisible : on le met de côté.
            let _ = std::fs::rename(&path, path.with_extension("json.corrompu"));
            eprintln!("{name} illisible ({e}), sauvegardé en .corrompu");
            T::default()
        }),
        Err(_) => T::default(),
    }
}

pub fn save_json<T: serde::Serialize>(name: &str, value: &T) -> std::io::Result<()> {
    let path = data_dir().join(name);
    let tmp = path.with_extension("json.tmp");
    let s = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, s)?;
    std::fs::rename(tmp, path)
}
