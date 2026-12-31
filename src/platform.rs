//! Desktop integration shared by the GUI, layout and export tools.
use std::{
    env,
    path::{Path, PathBuf},
};

pub const MAC: bool = cfg!(target_os = "macos");

fn home() -> Option<PathBuf> {
    env::var_os(if MAC { "HOME" } else { "USERPROFILE" })
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}
fn data_base(mac: bool, home: Option<PathBuf>, local: Option<PathBuf>) -> Option<PathBuf> {
    if mac {
        home.map(|h| h.join("Library/Application Support"))
    } else {
        local
    }
}
pub fn data_dir() -> PathBuf {
    env::var_os("RUSTXMIND_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            data_base(MAC, home(), env::var_os("LOCALAPPDATA").map(PathBuf::from))
                .unwrap_or_else(env::temp_dir)
                .join("RustXMind")
        })
}
pub fn desktops() -> Vec<PathBuf> {
    let Some(home) = home() else { return vec![] };
    let mut roots = vec![home.join("Desktop")];
    if !MAC {
        roots.push(home.join("OneDrive/Desktop"));
    }
    roots
}
pub fn fonts() -> Vec<PathBuf> {
    let mut paths: Vec<_> = env::var_os("RUSTXMIND_FONT")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    if MAC {
        let fonts = Path::new("/System/Library/Fonts");
        // Recent macOS versions can store PingFang as a system font asset.
        let assets = Path::new("/System/Library/AssetsV2");
        if !fonts.join("PingFang.ttc").is_file() {
            for group in std::fs::read_dir(assets).into_iter().flatten().flatten() {
                if !group
                    .file_name()
                    .to_string_lossy()
                    .starts_with("com_apple_MobileAsset_Font")
                {
                    continue;
                }
                for asset in std::fs::read_dir(group.path())
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let file = asset.path().join("AssetData/PingFang.ttc");
                    if file.is_file() {
                        paths.push(file);
                    }
                }
            }
        }
        for folder in [
            Some(fonts.to_owned()),
            Some(fonts.join("Supplemental")),
            Some(PathBuf::from("/Library/Fonts")),
            home().map(|p| p.join("Library/Fonts")),
        ]
        .into_iter()
        .flatten()
        {
            for file in [
                "PingFang.ttc",
                "STHeiti Light.ttc",
                "STHeiti Medium.ttc",
                "Songti.ttc",
                "Hiragino Sans GB.ttc",
                "Arial Unicode.ttf",
            ] {
                paths.push(folder.join(file));
            }
        }
    } else {
        let fonts = env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| "C:/Windows".into())
            .join("Fonts");
        for file in ["msyh.ttc", "simhei.ttf", "simsun.ttc", "arial.ttf"] {
            paths.push(fonts.join(file));
        }
    }
    paths
}

pub fn shortcut(label: &str) -> std::borrow::Cow<'_, str> {
    if MAC {
        label
            .replace("Ctrl+Y", "Cmd+Shift+Z")
            .replace("Ctrl+", "Cmd+")
            .replace("Alt+", "Option+")
            .into()
    } else {
        label.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn application_data_is_platform_specific() {
        let h = PathBuf::from("user");
        let local = PathBuf::from("local");
        assert_eq!(
            data_base(true, Some(h.clone()), Some(local.clone())),
            Some(h.join("Library/Application Support"))
        );
        assert_eq!(data_base(false, Some(h), Some(local.clone())), Some(local));
    }
    #[test]
    fn shortcut_labels_match_keymap() {
        assert_eq!(
            shortcut("Ctrl+Y"),
            if MAC { "Cmd+Shift+Z" } else { "Ctrl+Y" }
        );
    }
}
