//! Path selection and explicit dot-component opt-in without overriding ignore rules, and where the walk begins.
use super::Options;
use crate::{MAX_PATH_BYTES, MAX_PATH_COMPONENTS, ToolError, WorkspaceRoot};
use globset::{Glob, GlobMatcher};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Tasks' own files: their histories, spilled results and notes, and also people's digests and the shell's home. The runtime
/// keeps an ignore file of `*` there for git, and a project may leave the folder out itself.
const PRIVATE: &str = ".tqa";

pub(super) struct Filters {
    /// Where the walk begins: the workspace, or the one entry of [`PRIVATE`] that is named, whose own ignore files hold but
    /// none above it (TOOL-U-182). `None` when that entry isn't there or is a link.
    pub(super) start: Option<PathBuf>,
    root: PathBuf,
    target: PathBuf,
    glob: Option<GlobMatcher>,
    /// Whether the glob has no slash: then it is a file's name too, at any depth (TOOL-U-183).
    by_name: bool,
    dots: Vec<GlobMatcher>,
}
impl Filters {
    pub(super) fn new(workspace: &WorkspaceRoot, options: &Options<'_>) -> Result<Self, ToolError> {
        let target = workspace.resolve(options.path)?;
        reject_symlinks(workspace, options.path)?;
        let relative = target
            .strip_prefix(workspace.path())
            .map_err(|_| ToolError::PathOutsideWorkspace)?;
        let glob = options.glob.map(|glob| from_root(workspace, glob));
        let start = match inside_private(relative.to_str().unwrap_or_default(), "/path")? {
            None if relative.as_os_str().is_empty() => {
                match inside_private(glob.unwrap_or_default(), "/glob")? {
                    Some(name) if name.contains(['*', '?', '[', '{', '\\']) => {
                        return Err(unnamed("/glob"));
                    }
                    name => name,
                }
            }
            name => name,
        };
        let start = match start {
            None => Some(workspace.path().to_path_buf()),
            Some(name) => entry(&workspace.path().join(PRIVATE), name),
        };
        let mut dots = Vec::new();
        for part in relative
            .iter()
            .filter_map(|part| part.to_str())
            .chain(glob.unwrap_or("").split('/'))
        {
            if part.starts_with('.') && part != "." && part != ".." {
                dots.push(compile(part)?);
            }
        }
        Ok(Self {
            start,
            root: workspace.path().into(),
            target,
            glob: glob.map(compile).transpose()?,
            by_name: glob.is_some_and(|glob| !glob.contains('/')),
            dots,
        })
    }
    pub(super) fn matches(&self, entry: &ignore::DirEntry) -> Result<bool, ToolError> {
        let Some(kind) = entry.file_type() else {
            return Ok(false);
        };
        if kind.is_symlink() || !(kind.is_file() || kind.is_dir()) {
            return Ok(false);
        }
        let path = entry.path();
        if !(path.starts_with(&self.target) || kind.is_dir() && self.target.starts_with(path)) {
            return Ok(false);
        }
        let relative = path
            .strip_prefix(&self.root)
            .map_err(|_| ToolError::PathOutsideWorkspace)?;
        let text = relative
            .to_str()
            .ok_or_else(|| ToolError::PathInvalid("search paths must be UTF-8".into()))?;
        if text.len() > MAX_PATH_BYTES
            || relative.components().count() > MAX_PATH_COMPONENTS
            || text.chars().any(char::is_control)
        {
            return Err(ToolError::PathInvalid(
                "search path exceeds bounds or contains control characters".into(),
            ));
        }
        if relative
            .iter()
            .filter_map(|part| part.to_str())
            .any(|part| part.starts_with('.') && !self.dots.iter().any(|glob| glob.is_match(part)))
        {
            return Ok(false);
        }
        Ok(kind.is_dir() || self.named(relative))
    }
    /// Whether the glob holds for a file: for its path from the workspace, or for its name alone. The path counts without a
    /// slash too, as `src*` has always found what is in `src/`.
    fn named(&self, file: &Path) -> bool {
        self.glob.as_ref().is_none_or(|glob| {
            glob.is_match(file)
                || self.by_name && file.file_name().is_some_and(|name| glob.is_match(name))
        })
    }
}
/// A pattern that names [`PRIVATE`] as a path may: from `./` or from the workspace's full path. Any other is as it was.
fn from_root<'a>(workspace: &WorkspaceRoot, glob: &'a str) -> &'a str {
    let root = workspace.path().to_str().unwrap_or_default();
    let mut bare = glob
        .strip_prefix(root)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(glob);
    while let Some(rest) = bare.strip_prefix("./") {
        bare = rest;
    }
    if bare.split('/').next() == Some(PRIVATE) {
        bare
    } else {
        glob
    }
}
/// The entry of [`PRIVATE`] that `path`, relative to the workspace, names. The folder alone is refused: an empty answer would
/// read as "it was never said", and searching all of it is never meant.
fn inside_private<'a>(path: &'a str, argument: &str) -> Result<Option<&'a str>, ToolError> {
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    if parts.next() != Some(PRIVATE) {
        return Ok(None);
    }
    parts.next().map(Some).ok_or_else(|| unnamed(argument))
}
fn unnamed(argument: &str) -> ToolError {
    ToolError::invalid(
        argument,
        "name the file or folder inside .tqa, for example your history file",
    )
}
/// `name` in `folder`, when neither is a link.
fn entry(folder: &Path, name: &str) -> Option<PathBuf> {
    let path = folder.join(name);
    let real = |path: &Path| fs::symlink_metadata(path).is_ok_and(|found| !found.is_symlink());
    (name != "." && name != ".." && real(folder) && real(&path)).then_some(path)
}
fn compile(pattern: &str) -> Result<GlobMatcher, ToolError> {
    Glob::new(pattern)
        .map(|glob| glob.compile_matcher())
        .map_err(|_| ToolError::invalid("/glob", "invalid path glob"))
}
fn reject_symlinks(workspace: &WorkspaceRoot, path: &str) -> Result<(), ToolError> {
    let path = Path::new(path);
    let relative = if path.is_absolute() {
        path.strip_prefix(workspace.path())
            .map_err(|_| ToolError::PathOutsideWorkspace)?
    } else {
        path
    };
    let mut current = workspace.path().to_path_buf();
    for component in relative.components() {
        current.push(component);
        if fs::symlink_metadata(&current)?.file_type().is_symlink() {
            return Err(ToolError::PathInvalid(
                "search path must not traverse symlinks".into(),
            ));
        }
    }
    Ok(())
}
