//! [`SourcePath`]: a file's place in a source, relative to its root, checked
//! so no backend can be asked for anything outside it.

use std::fmt;

/// The longest path a source may name, in bytes (scanning.md#limits).
pub const MAX_PATH: usize = 4096;

/// A path relative to a source's root: `/`-separated names, none empty,
/// `.` or `..`, with no NUL, at most [`MAX_PATH`] bytes. The empty path is
/// the root itself.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SourcePath(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("the path is longer than {MAX_PATH} bytes")]
    TooLong,
    #[error("the path has a NUL")]
    Nul,
    #[error("the path starts at the top of a file system")]
    Absolute,
    #[error("the path has an empty name, `.` or `..`")]
    BadName,
}

impl SourcePath {
    /// The source's root.
    pub fn root() -> Self {
        Self::default()
    }

    pub fn new(path: impl Into<String>) -> Result<Self, PathError> {
        let path = path.into();
        if path.len() > MAX_PATH {
            return Err(PathError::TooLong);
        }
        if path.contains('\0') {
            return Err(PathError::Nul);
        }
        if path.is_empty() {
            return Ok(Self::root());
        }
        if path.starts_with('/') {
            return Err(PathError::Absolute);
        }
        if path.split('/').any(|name| name.is_empty() || name == "." || name == "..") {
            return Err(PathError::BadName);
        }
        Ok(Self(path))
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Its names, from the root down; none for the root.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|name| !name.is_empty())
    }

    /// The last name; none for the root.
    pub fn name(&self) -> Option<&str> {
        self.names().last()
    }

    /// The folder it's in; none for the root.
    pub fn parent(&self) -> Option<SourcePath> {
        if self.is_root() {
            return None;
        }
        Some(match self.0.rfind('/') {
            Some(at) => Self(self.0[..at].to_owned()),
            None => Self::root(),
        })
    }

    /// `name` inside this one. `name` is one name: no `/`.
    pub fn join(&self, name: &str) -> Result<SourcePath, PathError> {
        if name.is_empty() || name.contains('/') {
            return Err(PathError::BadName);
        }
        if self.is_root() { Self::new(name) } else { Self::new(format!("{}/{name}", self.0)) }
    }

    /// Whether `self` is `folder` or inside it.
    pub fn is_within(&self, folder: &SourcePath) -> bool {
        folder.is_root()
            || self.0 == folder.0
            || self.0.strip_prefix(&folder.0).is_some_and(|rest| rest.starts_with('/'))
    }
}

impl fmt::Display for SourcePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<&str> for SourcePath {
    type Error = PathError;

    fn try_from(path: &str) -> Result<Self, PathError> {
        Self::new(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_relative_paths() {
        let path = SourcePath::new("Movies/Heat (1995)/Heat.mkv").unwrap();
        assert_eq!(path.names().collect::<Vec<_>>(), ["Movies", "Heat (1995)", "Heat.mkv"]);
        assert_eq!(path.name(), Some("Heat.mkv"));
        assert_eq!(path.parent().unwrap().as_str(), "Movies/Heat (1995)");
        assert_eq!(SourcePath::new("a").unwrap().parent(), Some(SourcePath::root()));
        assert_eq!(SourcePath::root().parent(), None);
        assert!(SourcePath::new("").unwrap().is_root());
        // Kept as given: a name may hold what other systems wouldn't.
        assert!(SourcePath::new("a\\b/..c/c..").is_ok());
    }

    #[test]
    fn refuses_what_could_leave_the_root() {
        assert_eq!(SourcePath::new("/etc/passwd"), Err(PathError::Absolute));
        for bad in ["..", "a/../b", "a/./b", "a//b", "a/", "./a"] {
            assert_eq!(SourcePath::new(bad), Err(PathError::BadName), "{bad}");
        }
        assert_eq!(SourcePath::new("a\0b"), Err(PathError::Nul));
        assert_eq!(SourcePath::new("a".repeat(MAX_PATH + 1)), Err(PathError::TooLong));
        assert!(SourcePath::new("a".repeat(MAX_PATH)).is_ok());
        assert_eq!(SourcePath::root().join("a/b"), Err(PathError::BadName));
        assert_eq!(SourcePath::root().join(".."), Err(PathError::BadName));
        assert_eq!(SourcePath::root().join(""), Err(PathError::BadName));
        assert_eq!(SourcePath::new("a").unwrap().join(""), Err(PathError::BadName));
    }

    #[test]
    fn knows_what_is_within() {
        let folder = SourcePath::new("Movies/Heat").unwrap();
        assert!(SourcePath::new("Movies/Heat/a.mkv").unwrap().is_within(&folder));
        assert!(folder.is_within(&folder));
        assert!(!SourcePath::new("Movies/Heat 2/a.mkv").unwrap().is_within(&folder));
        assert!(folder.is_within(&SourcePath::root()));
        assert_eq!(folder.join("a.mkv").unwrap().as_str(), "Movies/Heat/a.mkv");
    }
}
