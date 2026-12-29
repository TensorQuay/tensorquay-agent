//! Path selection and explicit dot-component opt-in without overriding ignore rules, and where the walk begins.
use super::Options;
use crate::{MAX_PATH_BYTES, MAX_PATH_COMPONENTS, ToolError, WorkspaceRoot};
use globset::{Glob, GlobMatcher};
use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
};

/// Tasks' own files: their histories, spilled results and notes, and also people's digests and the shell's home. The runtime
/// keeps an ignore file of `*` there for git, and a project may leave the folder out itself.
const PRIVATE: &str = ".tqa";
/// In [`PRIVATE`], where each person of the workspace has a folder of their finished tasks' digests (ADR-0041).
const DIGESTS: [&str; 2] = ["memory", "tasks"];
/// What makes a part of a glob mean more than the one it spells.
const WILD: [char; 5] = ['*', '?', '[', '{', '\\'];

pub(super) struct Filters {
    /// Where the walk begins: the workspace, or the one entry of [`PRIVATE`] that is named, or the one person's
    /// digests, whose own ignore files hold but none above it (TOOL-U-182). `None` when that isn't there or is a link.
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
        let glob = glob.as_deref();
        let inside = match inside_private(relative.to_str().unwrap_or_default(), &[], "/path")
            .map_err(|refused| refused.said(options.own_digests))?
        {
            None if relative.as_os_str().is_empty() => {
                inside_private(glob.unwrap_or_default(), &WILD, "/glob")
                    .map_err(|refused| refused.said(options.own_digests))?
            }
            named => named,
        };
        let start = match inside {
            None => Some(workspace.path().to_path_buf()),
            Some(names) => entry(workspace.path(), &names),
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
        // Named, the walk begins inside it; a search of the workspace never goes in, with an ignore file there or without.
        if self.start.as_ref() == Some(&self.root) && relative.starts_with(PRIVATE) {
            return Ok(false);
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
/// A pattern that names [`PRIVATE`] as a path may: from `./` or from the workspace's full path, with `.` or nothing between
/// two slashes, and a folder alone for the files in it. Any other is as it was.
fn from_root<'a>(workspace: &WorkspaceRoot, glob: &'a str) -> Cow<'a, str> {
    let root = workspace.path().to_str().unwrap_or_default();
    let mut bare = glob
        .strip_prefix(root)
        .filter(|rest| rest.starts_with('/'))
        .map_or(glob, |rest| rest.trim_start_matches('/'));
    while let Some(rest) = bare.strip_prefix("./") {
        bare = rest.trim_start_matches('/');
    }
    if bare.split('/').next() != Some(PRIVATE) {
        return glob.into();
    }
    let mut plain = parts(bare).collect::<Vec<_>>().join("/");
    if workspace.path().join(&plain).is_dir() {
        plain.push_str("/**");
    }
    plain.into()
}
fn parts(path: &str) -> impl Iterator<Item = &str> {
    path.split('/')
        .filter(|part| !part.is_empty() && *part != ".")
}
/// Why a search in [`PRIVATE`] is refused, and for which argument. An empty answer would read as "it was never said".
enum Refused<'a> {
    /// The folder alone, with every task's and every person's files: searching all of it is never meant.
    All(&'a str),
    /// The digests of everyone in the workspace.
    Digests(&'a str),
}
impl Refused<'_> {
    /// What the agent is told to name instead: `own` is its person's folder of digests.
    fn said(&self, own: Option<&str>) -> ToolError {
        match self {
            Self::All(argument) => ToolError::invalid(
                argument,
                "name the file or folder inside .tqa, for example your history file",
            ),
            Self::Digests(argument) => {
                let folder = format!("{PRIVATE}/{}", DIGESTS.join("/"));
                let yours = own.map_or_else(String::new, |own| {
                    format!(", for example your own person's, {folder}/{own}")
                });
                ToolError::invalid(
                    argument,
                    &format!("name one person's folder in {folder}{yours}"),
                )
            }
        }
    }
}
/// The entry of [`PRIVATE`] that `path`, relative to the workspace, names, as the folders on the way to it; for the digests
/// that is one person's folder. A part that holds one of `wild` names nothing.
fn inside_private<'a>(
    path: &'a str,
    wild: &[char],
    argument: &'a str,
) -> Result<Option<Vec<&'a str>>, Refused<'a>> {
    let mut parts = parts(path);
    if parts.next() != Some(PRIVATE) {
        return Ok(None);
    }
    let mut named = || parts.next().filter(|part| !part.contains(wild));
    let name = named().ok_or(Refused::All(argument))?;
    if name != DIGESTS[0] {
        return Ok(Some(vec![PRIVATE, name]));
    }
    let within = named().ok_or(Refused::Digests(argument))?;
    if within != DIGESTS[1] {
        return Ok(Some(vec![PRIVATE, name, within]));
    }
    let person = named().ok_or(Refused::Digests(argument))?;
    Ok(Some(vec![PRIVATE, name, within, person]))
}
/// What `names` lead to from `folder`, when none of them is a link.
fn entry(folder: &Path, names: &[&str]) -> Option<PathBuf> {
    let mut path = folder.to_path_buf();
    for name in names {
        path.push(name);
        if *name == ".." || fs::symlink_metadata(&path).map_or(true, |found| found.is_symlink()) {
            return None;
        }
    }
    Some(path)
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
