use std::path::PathBuf;

/// Runtime configuration read from `HOST`, `PORT`, `TASKTRACKER_DB` and `TASKTRACKER_DIST`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub db_path: PathBuf,
    /// Explicit `TASKTRACKER_DIST`; `None` means resolve the default layout at startup.
    pub dist: Option<PathBuf>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("PORT must be an integer between 1 and 65535, got {0:?}")]
    BadPort(String),
    #[error("cannot determine the database location: set TASKTRACKER_DB or HOME")]
    NoHome,
}

impl Config {
    /// Build from an environment lookup (injectable for tests).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let non_empty = |k: &str| get(k).filter(|v| !v.is_empty());
        let port = match non_empty("PORT") {
            None => 1717,
            Some(p) => match p.parse::<u16>() {
                Ok(n) if n > 0 => n,
                _ => return Err(ConfigError::BadPort(p)),
            },
        };
        let db_path = match non_empty("TASKTRACKER_DB") {
            Some(p) => PathBuf::from(p),
            None => PathBuf::from(non_empty("HOME").ok_or(ConfigError::NoHome)?)
                .join(".tasktracker")
                .join("tasktracker.db"),
        };
        Ok(Self {
            host: non_empty("HOST").unwrap_or_else(|| "127.0.0.1".into()),
            port,
            db_path,
            dist: non_empty("TASKTRACKER_DIST").map(PathBuf::from),
        })
    }

    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// The directory holding the built web app: the explicit override, else `web/dist`
    /// next to the executable's install root or the repository (compile-time) root.
    pub fn resolve_dist(&self) -> PathBuf {
        if let Some(d) = &self.dist {
            return d.clone();
        }
        if let Ok(exe) = std::env::current_exe() {
            for dir in exe.ancestors().skip(1).take(4) {
                let cand = dir.join("web").join("dist");
                if cand.join("index.html").is_file() {
                    return cand;
                }
            }
        }
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("web")
            .join("dist")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let m: HashMap<_, _> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_lookup(|k| m.get(k).cloned())
    }

    #[test]
    fn defaults_and_overrides() {
        let c = cfg(&[("HOME", "/h")]).unwrap();
        assert_eq!((c.host.as_str(), c.port), ("127.0.0.1", 1717));
        assert_eq!(c.db_path, PathBuf::from("/h/.tasktracker/tasktracker.db"));
        let c = cfg(&[
            ("HOST", "0.0.0.0"),
            ("PORT", "8080"),
            ("TASKTRACKER_DB", "/x.db"),
            ("TASKTRACKER_DIST", "/d"),
        ])
        .unwrap();
        assert_eq!((c.host.as_str(), c.port), ("0.0.0.0", 8080));
        assert_eq!(c.db_path, PathBuf::from("/x.db"));
        assert_eq!(c.resolve_dist(), PathBuf::from("/d"));
    }

    #[test]
    fn rejects_bad_port_and_missing_home() {
        assert_eq!(
            cfg(&[("HOME", "/h"), ("PORT", "abc")]),
            Err(ConfigError::BadPort("abc".into()))
        );
        assert_eq!(
            cfg(&[("HOME", "/h"), ("PORT", "0")]),
            Err(ConfigError::BadPort("0".into()))
        );
        assert_eq!(cfg(&[]), Err(ConfigError::NoHome));
    }
}
