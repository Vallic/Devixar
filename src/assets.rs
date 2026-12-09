//! Icons beyond the UI kit's default set, embedded one by one.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        ArrowDownToDot,
        ArrowUpFromDot,
        Blocks,
        Brain,
        Bug,
        CircleDashed,
        CircleStop,
        Columns2,
        Container,
        Contrast,
        Database,
        Download,
        FileArchive,
        FileBraces,
        FileCode,
        FileImage,
        FileSpreadsheet,
        FileTerminal,
        FileType,
        Files,
        FolderTree,
        Funnel,
        GitBranch,
        GitGraph,
        Hammer,
        KeyRound,
        Keyboard,
        ListChecks,
        ListTodo,
        ListTree,
        LocateFixed,
        MessageSquareText,
        Package,
        Phone,
        PhoneOff,
        Play,
        RedoDot,
        Scan,
        ScrollText,
        Server,
        Shield,
        ShieldAlert,
        ShieldCheck,
        Shrink,
        Sparkles,
        Square,
        SquareFunction,
        SquarePen,
        SquarePlay,
        Table,
        TextSearch,
        Trash,
        Wrench,
        ZoomIn,
        ZoomOut
    ]
);

/// The app icon, for the title bar.
pub const LOGO: &str = "brand/devixar.svg";

/// A filled dot, painted in the breakpoint color.
const BREAKPOINT_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="7" fill="currentColor"/></svg>"#;
/// A ring around a dot: a breakpoint with a condition, hit count or log
/// message.
const CONDITION_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="7.5" fill="none" stroke="currentColor" stroke-width="3"/><circle cx="12" cy="12" r="2.5" fill="currentColor"/></svg>"#;
/// An arrow, for the line the program is paused on.
const EXECUTION_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 8h9V4l8 8-8 8v-4H4z" fill="currentColor"/></svg>"#;

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == LOGO {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/devixar.svg"))));
        }
        if path == crate::debugger::BREAKPOINT_ICON {
            return Ok(Some(Cow::Borrowed(BREAKPOINT_SVG.as_bytes())));
        }
        if path == crate::debugger::CONDITION_ICON {
            return Ok(Some(Cow::Borrowed(CONDITION_SVG.as_bytes())));
        }
        if path == crate::debugger::EXECUTION_ICON {
            return Ok(Some(Cow::Borrowed(EXECUTION_SVG.as_bytes())));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}
