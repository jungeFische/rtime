//! Optional user configuration. rtime only reads this file; it never writes it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

pub const CONFIG_ENV_VAR: &str = "RTIME_CONFIG";

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    // `Option` so a half-written file (`favorites:` with nothing below it yet)
    // loads instead of failing.
    #[serde(default)]
    favorites: Option<BTreeMap<String, Option<Vec<String>>>>,
}

/// Favorite descriptions keyed by account. A key ending in `*` matches every
/// account that starts with the rest of the key, so `*` alone matches all.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Favorites(BTreeMap<String, Vec<String>>);

impl Favorites {
    #[cfg(test)]
    pub fn from_pairs(pairs: &[(&str, &[&str])]) -> Self {
        Self(
            pairs
                .iter()
                .map(|(key, texts)| (key.to_string(), texts.iter().map(|t| t.to_string()).collect()))
                .collect(),
        )
    }

    /// Favorites that apply to `account`: the exact key first, then patterns
    /// from the most to the least specific.
    pub fn for_account(&self, account: &str) -> Vec<String> {
        let mut groups: Vec<(usize, &Vec<String>)> = self
            .0
            .iter()
            .filter_map(|(key, texts)| match key.strip_suffix('*') {
                Some(prefix) => account.starts_with(prefix).then_some((prefix.len(), texts)),
                None => (key == account).then_some((usize::MAX, texts)),
            })
            .collect();
        groups.sort_by(|a, b| b.0.cmp(&a.0));
        groups.into_iter().flat_map(|(_, texts)| texts.iter().cloned()).collect()
    }
}

/// `RTIME_CONFIG`, else `$XDG_CONFIG_HOME/rtime/config.yaml`, else
/// `~/.config/rtime/config.yaml`.
pub fn config_path(
    rtime_config: Option<OsString>,
    xdg_config_home: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    let non_empty = |v: Option<OsString>| v.filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(path) = non_empty(rtime_config) {
        return Some(path);
    }
    let base = non_empty(xdg_config_home).or_else(|| non_empty(home).map(|h| h.join(".config")))?;
    Some(base.join("rtime").join("config.yaml"))
}

/// A missing file means no favorites, not an error.
pub fn load_favorites(path: &Path) -> Result<Favorites, String> {
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Favorites::default()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let has_content = contents
        .lines()
        .map(str::trim)
        .any(|line| !line.is_empty() && !line.starts_with('#'));
    if !has_content {
        return Ok(Favorites::default());
    }
    let config: ConfigFile =
        serde_saphyr::from_str(&contents).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Favorites(
        config
            .favorites
            .unwrap_or_default()
            .into_iter()
            .map(|(key, texts)| (key, texts.unwrap_or_default()))
            .collect(),
    ))
}

/// The favorites file and what was last read from it. It is re-read on every
/// use, so edits apply without restarting rtime.
#[derive(Debug, Default)]
pub struct FavoritesSource {
    path: Option<PathBuf>,
    favorites: Favorites,
    last_error: Option<String>,
}

impl FavoritesSource {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub fn fixed(favorites: Favorites) -> Self {
        Self {
            favorites,
            ..Self::default()
        }
    }

    pub fn favorites(&self) -> &Favorites {
        &self.favorites
    }

    /// Re-read the file. A broken file keeps the last good favorites, and its
    /// error is returned only once, not on every refresh.
    pub fn refresh(&mut self) -> Option<String> {
        let path = self.path.as_ref()?;
        match load_favorites(path) {
            Ok(favorites) => {
                self.favorites = favorites;
                self.last_error = None;
                None
            }
            Err(e) if self.last_error.as_ref() == Some(&e) => None,
            Err(e) => {
                self.last_error = Some(e.clone());
                Some(format!("Favorites not loaded — {e}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config(name: &str, contents: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("rtime_config_test_{name}.yaml"));
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn exact_key_wins_over_patterns_and_longer_prefix_over_shorter() {
        let favorites = Favorites::from_pairs(&[
            ("*", &["Everywhere"]),
            ("ACME-*", &["Short prefix"]),
            ("ACME-WARTUNG-*", &["Long prefix"]),
            ("ACME-WARTUNG-2027", &["Exact"]),
            ("OTHER", &["Unrelated"]),
        ]);
        assert_eq!(
            favorites.for_account("ACME-WARTUNG-2027"),
            vec!["Exact", "Long prefix", "Short prefix", "Everywhere"]
        );
        assert_eq!(favorites.for_account(""), vec!["Everywhere"]);
    }

    #[test]
    fn path_prefers_env_override_then_xdg_then_home() {
        let os = |s: &str| Some(OsString::from(s));
        assert_eq!(
            config_path(os("/x/rtime.yaml"), os("/xdg"), os("/home/u")),
            Some(PathBuf::from("/x/rtime.yaml"))
        );
        assert_eq!(
            config_path(os(""), os("/xdg"), os("/home/u")),
            Some(PathBuf::from("/xdg/rtime/config.yaml"))
        );
        assert_eq!(
            config_path(None, None, os("/home/u")),
            Some(PathBuf::from("/home/u/.config/rtime/config.yaml"))
        );
        assert_eq!(config_path(None, None, None), None);
    }

    #[test]
    fn loads_favorites_and_tolerates_empty_sections() {
        let path = temp_config(
            "valid",
            "# comment\nfavorites:\n  INT-ORGA:\n    - Daily\n    - Weekly\n  \"ACME-*\":\n",
        );
        let favorites = load_favorites(&path).unwrap();
        assert_eq!(favorites.for_account("INT-ORGA"), vec!["Daily", "Weekly"]);
        assert!(favorites.for_account("ACME-X").is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn missing_blank_and_comment_only_files_mean_no_favorites() {
        let missing = std::env::temp_dir().join("rtime_config_test_does_not_exist.yaml");
        assert_eq!(load_favorites(&missing), Ok(Favorites::default()));
        for (name, contents) in [("blank", "\n  \n"), ("comments", "# favorites:\n"), ("null", "favorites:\n")] {
            let path = temp_config(name, contents);
            assert_eq!(load_favorites(&path), Ok(Favorites::default()), "{name}");
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn unknown_keys_are_errors_so_typos_do_not_go_unnoticed() {
        let path = temp_config("typo", "favourites:\n  A:\n    - x\n");
        assert!(load_favorites(&path).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn refresh_reports_a_broken_file_once_and_keeps_the_last_good_favorites() {
        let path = temp_config("refresh", "favorites:\n  A:\n    - Daily\n");
        let mut source = FavoritesSource::new(Some(path.clone()));
        assert_eq!(source.refresh(), None);
        assert_eq!(source.favorites().for_account("A"), vec!["Daily"]);

        std::fs::write(&path, "favorites: [unclosed\n").unwrap();
        assert!(source.refresh().is_some());
        assert_eq!(source.refresh(), None, "same error is not repeated");
        assert_eq!(source.favorites().for_account("A"), vec!["Daily"]);

        std::fs::write(&path, "favorites:\n  A:\n    - Weekly\n").unwrap();
        assert_eq!(source.refresh(), None);
        assert_eq!(source.favorites().for_account("A"), vec!["Weekly"]);
        let _ = std::fs::remove_file(path);
    }
}
