//! Where a link or an image in a Markdown text leads. The text can come from
//! anyone, so a link reaches nothing outside the folder it belongs to.

use std::path::{Component, PathBuf};

use percent_encoding::percent_decode_str;

/// Where the paths in a text start.
#[derive(Clone, Debug, PartialEq)]
pub struct Base {
    /// The folder of the file.
    pub folder: PathBuf,
    /// The folder no path leaves: the workspace, or for a file in none, its
    /// own folder. A path that starts with `/` starts here.
    pub root: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// For the browser, or the mail app.
    Web(String),
    /// In the same text.
    Heading(String),
    File {
        path: PathBuf,
        heading: Option<String>,
    },
}

/// Why a link is not followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It is for another program, such as `file:` or `vscode:`.
    Scheme,
    /// The text is a note, which is in no folder.
    NoFolder,
    Outside,
    Missing,
    /// The path is a folder.
    Folder,
}

/// Looks up a link. `base` is `None` for a note.
pub fn resolve(address: &str, base: Option<&Base>) -> Result<Link, Refusal> {
    let address = address.trim();
    if let Some(scheme) = scheme(address) {
        return match scheme.to_lowercase().as_str() {
            "http" | "https" | "mailto" => Ok(Link::Web(address.to_owned())),
            _ => Err(Refusal::Scheme),
        };
    }
    // `//host/path` is an address without its scheme.
    if address.starts_with("//") {
        return Err(Refusal::Scheme);
    }
    let (path, heading) = match address.split_once('#') {
        Some((path, heading)) => (path, Some(decoded(heading))),
        None => (address, None),
    };
    let heading = heading.filter(|heading| !heading.is_empty());
    if path.is_empty() {
        return Ok(Link::Heading(heading.unwrap_or_default()));
    }
    let base = base.ok_or(Refusal::NoFolder)?;
    let path = inside(path, base).ok_or(Refusal::Outside)?;
    let path = std::fs::canonicalize(path).map_err(|_| Refusal::Missing)?;
    // A symbolic link can lead out.
    let root = std::fs::canonicalize(&base.root).map_err(|_| Refusal::Missing)?;
    if !path.starts_with(root) {
        return Err(Refusal::Outside);
    }
    if path.is_dir() {
        return Err(Refusal::Folder);
    }
    Ok(Link::File { path, heading })
}

/// The file of an image. `None` for one on the web, for one outside the root,
/// and for any in a note. Does not look at the disk: the preview asks for
/// every image on every frame.
pub fn image(address: &str, base: Option<&Base>) -> Option<PathBuf> {
    let address = address.trim();
    if scheme(address).is_some() || address.starts_with("//") {
        return None;
    }
    let (path, _) = address.split_once('#').unwrap_or((address, ""));
    inside(path, base?)
}

/// The absolute path, unless it leaves the root.
fn inside(address: &str, base: &Base) -> Option<PathBuf> {
    let (path, _) = address.split_once('?').unwrap_or((address, ""));
    let path = decoded(path);
    let full = match path.strip_prefix('/') {
        Some(from_root) => base.root.join(from_root.trim_start_matches('/')),
        None => base.folder.join(path),
    };
    let mut plain = PathBuf::new();
    for part in full.components() {
        match part {
            Component::ParentDir => {
                plain.pop();
            }
            Component::CurDir => {}
            part => plain.push(part),
        }
    }
    plain.starts_with(&base.root).then_some(plain)
}

fn decoded(text: &str) -> String {
    match percent_decode_str(text).decode_utf8() {
        Ok(decoded) => decoded.into_owned(),
        Err(_) => text.to_owned(),
    }
}

/// `https` in `https://…`.
fn scheme(address: &str) -> Option<&str> {
    let (scheme, _) = address.split_once(':')?;
    let mut characters = scheme.chars();
    let is_scheme = characters.next()?.is_ascii_alphabetic()
        && characters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    is_scheme.then_some(scheme)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A workspace with `docs/guide.md` and a folder beside it.
    fn workspace() -> (tempfile::TempDir, Base) {
        let folder = tempfile::tempdir().unwrap();
        let top = std::fs::canonicalize(folder.path()).unwrap();
        let root = top.join("web");
        std::fs::create_dir_all(root.join("docs/日本 語")).unwrap();
        for name in ["README.md", "docs/guide.md", "docs/日本 語/a#b.md"] {
            std::fs::write(root.join(name), "text").unwrap();
        }
        std::fs::write(top.join("secret.txt"), "secret").unwrap();
        let base = Base {
            folder: root.join("docs"),
            root,
        };
        (folder, base)
    }

    fn file(path: PathBuf, heading: Option<&str>) -> Result<Link, Refusal> {
        Ok(Link::File {
            path,
            heading: heading.map(str::to_owned),
        })
    }

    #[test]
    fn web_links_and_headings_need_no_folder() {
        for address in [
            "https://example.com/a#b",
            "HTTP://example.com",
            "mailto:a@example.com",
        ] {
            assert_eq!(resolve(address, None), Ok(Link::Web(address.into())));
        }
        let heading = |name: &str| Ok(Link::Heading(name.into()));
        assert_eq!(resolve("#next-steps", None), heading("next-steps"));
        assert_eq!(resolve("#%E6%AC%A1", None), heading("次"));
        assert_eq!(resolve("#", None), heading(""));
        assert_eq!(resolve("guide.md", None), Err(Refusal::NoFolder));
    }

    #[test]
    fn links_for_other_programs_are_refused() {
        let (_folder, base) = workspace();
        for address in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "vscode://open",
            "x-apple.systempreferences:",
            "//example.com/a.md",
        ] {
            assert_eq!(resolve(address, Some(&base)), Err(Refusal::Scheme));
            assert_eq!(image(address, Some(&base)), None);
        }
    }

    #[test]
    fn relative_links_start_at_the_file() {
        let (_folder, base) = workspace();
        let guide = base.folder.join("guide.md");
        let resolve = |address: &str| resolve(address, Some(&base));
        assert_eq!(resolve("guide.md"), file(guide.clone(), None));
        assert_eq!(
            resolve("./guide.md#a%20b"),
            file(guide.clone(), Some("a b"))
        );
        assert_eq!(resolve("guide.md?raw=true"), file(guide.clone(), None));
        assert_eq!(resolve("/docs/guide.md"), file(guide, None));
        assert_eq!(
            resolve("../README.md"),
            file(base.root.join("README.md"), None)
        );
        assert_eq!(
            resolve("%E6%97%A5%E6%9C%AC%20%E8%AA%9E/a%23b.md"),
            file(base.folder.join("日本 語/a#b.md"), None)
        );
        assert_eq!(resolve("gone.md"), Err(Refusal::Missing));
        assert_eq!(resolve(".."), Err(Refusal::Folder));
    }

    #[test]
    fn nothing_leads_out_of_the_root() {
        let (_folder, base) = workspace();
        let out = base.root.join("docs/out");
        std::os::unix::fs::symlink(base.root.parent().unwrap(), out).unwrap();
        for address in [
            "../../secret.txt",
            "/../secret.txt",
            "%2E%2E/%2e%2e/secret.txt",
            "out/secret.txt",
            "../../../../../../../../etc/passwd",
        ] {
            assert_eq!(resolve(address, Some(&base)), Err(Refusal::Outside));
        }
        // An absolute path starts at the root.
        assert_eq!(resolve("/etc/passwd", Some(&base)), Err(Refusal::Missing));
        assert_eq!(image("../../../dev/zero", Some(&base)), None);
        assert_eq!(
            image("/dev/zero", Some(&base)),
            Some(base.root.join("dev/zero"))
        );
    }

    #[test]
    fn images_are_paths() {
        let (_folder, base) = workspace();
        assert_eq!(
            image("img/a%20b.png?raw=true", Some(&base)),
            Some(base.folder.join("img/a b.png"))
        );
        assert_eq!(
            image("100%.png", Some(&base)),
            Some(base.folder.join("100%.png"))
        );
        assert_eq!(image("https://example.com/a.png", Some(&base)), None);
        assert_eq!(image("a.png", None), None);
    }
}
