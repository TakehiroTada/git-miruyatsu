//! Icons beyond gpui-component's default set, embedded on demand.

use std::borrow::Cow;

use gpui_kit::{AssetSource, SharedString, assets::icon_assets};

icon_assets!(
    ExtraIcons,
    [
        GitBranch,
        GitBranchPlus,
        GitCommitHorizontal,
        Archive,
        ArchiveRestore,
        ArrowDownToLine,
        ArrowUpFromLine,
        CloudDownload,
        Tag,
        Pencil
    ]
);

/// The default component icons plus [`ExtraIcons`].
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
