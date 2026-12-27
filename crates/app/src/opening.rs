//! Paths from outside: Finder, the Dock and the shell.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use kotoba_note_core::DATA_FOLDER_VARIABLE;
use url::Url;

/// What macOS asks to open. It speaks of files as `file://` addresses.
pub fn paths(urls: Vec<String>) -> Vec<PathBuf> {
    urls.iter()
        .filter_map(|url| Url::parse(url).ok()?.to_file_path().ok())
        .collect()
}

/// What to do with the arguments of the command line.
pub enum Start {
    /// Opens a window, with these files and folders in it.
    Window(Vec<PathBuf>),
    /// Another copy has it now, or there was nothing to open.
    Exit(ExitCode),
}

pub fn start() -> Start {
    let mut paths = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match std::fs::canonicalize(&argument) {
            Ok(path) => paths.push(path),
            Err(error) => {
                eprintln!("kotoba-note: {}: {error}", Path::new(&argument).display());
                return Start::Exit(ExitCode::from(2));
            }
        }
    }
    if paths.is_empty() {
        return Start::Window(paths);
    }
    // From a shell, the program in the app may be one of two: macOS passes the
    // paths to the copy that runs. A copy with a data folder of its own is a
    // different one.
    let program = std::env::current_exe().and_then(std::fs::canonicalize);
    let bundle = program.ok().and_then(|program| bundle_of(&program));
    match bundle {
        Some(bundle) if std::env::var_os(DATA_FOLDER_VARIABLE).is_none() => {
            let opened = std::process::Command::new("/usr/bin/open")
                .arg("-a")
                .arg(bundle)
                .args(paths)
                .status();
            Start::Exit(match opened {
                Ok(status) if status.success() => ExitCode::SUCCESS,
                _ => ExitCode::FAILURE,
            })
        }
        _ => Start::Window(paths),
    }
}

/// The app a program is the main program of.
fn bundle_of(program: &Path) -> Option<PathBuf> {
    let contents = program.parent()?.parent()?;
    let bundle = contents.parent()?;
    let is_bundle = program.parent()?.ends_with("Contents/MacOS")
        && bundle
            .extension()
            .is_some_and(|extension| extension == "app");
    is_bundle.then(|| bundle.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_become_paths() {
        let urls = [
            "file:///tmp/a%20b.md",
            "file:///tmp/%E3%83%8E%E3%83%BC%E3%83%88.md",
            "https://example.com/c.md",
            "nonsense",
        ];
        assert_eq!(
            paths(urls.map(str::to_owned).to_vec()),
            [
                PathBuf::from("/tmp/a b.md"),
                PathBuf::from("/tmp/ノート.md")
            ]
        );
    }

    #[test]
    fn a_program_knows_its_app() {
        assert_eq!(
            bundle_of(Path::new(
                "/Applications/Note.app/Contents/MacOS/kotoba-note"
            )),
            Some(PathBuf::from("/Applications/Note.app"))
        );
        assert_eq!(bundle_of(Path::new("/work/target/debug/kotoba-note")), None);
    }
}
