//! The icons in use. The component library bundles only those its own controls
//! need; the few others are added here.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::component::Icon;
use gpui_kit::{AssetSource, Result, SharedString, Styled as _, px};

pub use gpui_kit::assets::IconName;

icon_assets!(
    Extra,
    [Columns2, Eye, FolderPlus, Languages, Pencil, TriangleAlert]
);

/// The library's icons and the ones picked here.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match Extra.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(Extra.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// An icon at the size the interface uses, in the colour of the text around it.
pub fn icon(name: IconName) -> Icon {
    Icon::new(name).size(px(16.))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An icon that is not bundled is drawn as nothing, without an error.
    #[test]
    fn every_icon_in_use_is_bundled() {
        for name in [
            IconName::CaseSensitive,
            IconName::Check,
            IconName::ChevronDown,
            IconName::ChevronRight,
            IconName::ChevronUp,
            IconName::Close,
            IconName::Columns2,
            IconName::Eye,
            IconName::File,
            IconName::Folder,
            IconName::FolderOpen,
            IconName::FolderPlus,
            IconName::Languages,
            IconName::Palette,
            IconName::PanelLeft,
            IconName::Pencil,
            IconName::Plus,
            IconName::TriangleAlert,
            IconName::WholeWord,
        ] {
            let path = name.path();
            assert!(AppAssets.load(&path).unwrap().is_some(), "{path}");
        }
    }
}
