//! Settings → About: version, updates, links, who uses Devixar, and the
//! open-source licenses.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::settings::Settings;
use crate::update::{self, Status, Updater};

const WEBSITE: &str = "https://devixar.com";

/// Products built with Devixar: name, link, one sentence.
const USED_BY: &[(&str, &str, &str)] = &[
    (
        "Vallic Cloud",
        "https://vallic.com",
        "A cloud platform for web applications: deploy, open a shell or move a database from the vallic command line.",
    ),
    (
        "MorphGate",
        "https://morphgate.com",
        "An SSH client for desktop, Android and iOS, with an end-to-end encrypted vault.",
    ),
    (
        "Photos.sh",
        "https://photos.sh",
        "Image tools for product photos in e-commerce.",
    ),
    (
        "VersionLock",
        "https://versionlock.com",
        "Dependency health for agencies: checks what every client site runs, from composer.lock to PHP and the database, against security advisories, new releases and end-of-life dates.",
    ),
];

fn link_button(id: &'static str, label: &'static str, url: String) -> Button {
    Button::new(id)
        .label(label)
        .icon(IconName::ExternalLink)
        .outline()
        .small()
        .on_click(move |_, _, cx| cx.open_url(&url))
}

pub fn page(cx: &App) -> SettingPage {
    let licenses = crate::licenses::licenses();
    let summary: Vec<String> = licenses
        .summary()
        .into_iter()
        .take(4)
        .map(|(license, n)| format!("{license} ({n})"))
        .collect();
    let version = SettingItem::new(
        format!("{} {}", crate::APP_TITLE, crate::VERSION),
        SettingField::render(|_, _, cx| {
            let theme = cx.theme();
            h_flex()
                .gap_2()
                .child(img(crate::assets::LOGO).size(px(40.)))
                .child(div().text_xs().text_color(theme.muted_foreground).child(update::package().label()))
        }),
    )
    .description(format!(
        "A fast, native code editor. Free software under the GNU General Public License, version 3 or later. {} · {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    let links = SettingItem::new(
        "Links",
        SettingField::render(|_, _, _| {
            h_flex()
                .gap_2()
                .child(link_button("about-site", "Website", WEBSITE.into()))
                .child(link_button(
                    "about-docs",
                    "Documentation",
                    format!("{}/tree/main/docs", update::REPOSITORY),
                ))
                .child(link_button(
                    "about-source",
                    "Source",
                    update::REPOSITORY.into(),
                ))
                .child(link_button(
                    "about-issues",
                    "Report a Problem",
                    format!("{}/issues", update::REPOSITORY),
                ))
        }),
    );

    let used_by = USED_BY.iter().map(|(name, url, sentence)| {
        let url = url.to_string();
        SettingItem::new(
            *name,
            SettingField::render(move |_, _, _| link_button("used-by", "Visit", url.clone())),
        )
        .description(*sentence)
    });

    SettingPage::new("About")
        .icon(IconName::Info)
        .group(SettingGroup::new().items([version, links]))
        .group(updates_group(cx))
        .group(crate::settings_view::section("Used by").items(used_by))
        .group(
            crate::settings_view::section("Open source").item(
                SettingItem::new(
                    "Open-source licenses",
                    SettingField::render(|_, _, _| {
                        Button::new("about-licenses")
                            .label("View Licenses")
                            .icon(IconName::BookOpen)
                            .outline()
                            .small()
                            .on_click(|_, window, cx| crate::licenses::open(window, cx))
                    }),
                )
                .description(format!(
                    "{} is built on {} open-source components: {}{}.",
                    crate::APP_TITLE,
                    licenses.components.len(),
                    summary.join(", "),
                    if licenses.summary().len() > 4 {
                        ", …"
                    } else {
                        ""
                    }
                )),
            ),
        )
}

fn updates_group(cx: &App) -> SettingGroup {
    // Built each frame: the release notes show while an update is offered.
    let notes = match Updater::status(cx) {
        Status::Available(release) => Some(note_blocks(&release.notes)),
        _ => None,
    }
    .filter(|blocks| !blocks.is_empty());
    let group = crate::settings_view::section("Updates").items([
        SettingItem::new(
            "Check for updates automatically",
            SettingField::switch(|cx| Settings::global(cx).check_for_updates, |value, cx| {
                match Settings::set("check_for_updates", value) {
                    Ok(()) => cx.set_global(Settings::load()),
                    Err(err) => log::warn!("{err}"),
                }
            }),
        )
        .description("At startup and twice a day, from GitHub Releases. Downloads are installed only when their signature matches."),
        SettingItem::new(
            "Status",
            SettingField::render(|_, _, cx| {
                let status = Updater::status(cx);
                let theme = cx.theme();
                let (text, buttons) = status_view(&status);
                v_flex()
                    .gap_1()
                    .items_end()
                    .child(div().text_sm().text_color(theme.muted_foreground).child(text))
                    .child(h_flex().gap_2().children(buttons))
            }),
        )
        .description(update_description()),
    ]);
    match notes {
        Some(blocks) => group.item(SettingItem::render(move |_, _, cx| notes_view(&blocks, cx))),
        None => group,
    }
}

/// A piece of release notes (a section of CHANGELOG.md).
#[derive(Debug, PartialEq)]
enum NoteBlock {
    Heading(String),
    Bullet(String),
    Text(String),
}

/// Release notes as headings, list items and paragraphs, with the lines
/// Markdown wraps joined, and links and code marks reduced to their text.
fn note_blocks(notes: &str) -> Vec<NoteBlock> {
    let mut blocks = Vec::new();
    // The last block takes the lines that continue it.
    let mut open = false;
    for line in notes.lines() {
        let line = line.trim();
        if line.is_empty() {
            open = false;
        } else if let Some(heading) = line.strip_prefix('#') {
            blocks.push(NoteBlock::Heading(
                heading.trim_start_matches('#').trim().into(),
            ));
            open = false;
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            blocks.push(NoteBlock::Bullet(item.trim().into()));
            open = true;
        } else if open
            && let Some(NoteBlock::Bullet(text) | NoteBlock::Text(text)) = blocks.last_mut()
        {
            text.push(' ');
            text.push_str(line);
        } else {
            blocks.push(NoteBlock::Text(line.into()));
            open = true;
        }
    }
    let link = regex::Regex::new(r"\[([^\]]*)\]\([^)]*\)").expect("valid pattern");
    let plain = |text: &mut String| {
        *text = link
            .replace_all(text, "$1")
            .replace("**", "")
            .replace('`', "");
    };
    for block in &mut blocks {
        match block {
            NoteBlock::Heading(text) | NoteBlock::Bullet(text) | NoteBlock::Text(text) => {
                plain(text)
            }
        }
    }
    blocks
}

/// The release notes, the width of the page, under the update's status.
fn notes_view(blocks: &[NoteBlock], cx: &App) -> AnyElement {
    let theme = cx.theme();
    let mut list = v_flex()
        .w_full()
        .gap_1()
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary)
        .text_sm();
    for (ix, block) in blocks.iter().enumerate() {
        list = list.child(match block {
            NoteBlock::Heading(text) => div()
                .when(ix > 0, |d| d.pt_2())
                .font_weight(FontWeight::SEMIBOLD)
                .child(text.clone()),
            NoteBlock::Bullet(text) => h_flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child("•"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(text.clone()),
                ),
            NoteBlock::Text(text) => div()
                .whitespace_normal()
                .text_color(theme.muted_foreground)
                .child(text.clone()),
        });
    }
    list.into_any_element()
}

fn update_description() -> String {
    match update::package() {
        update::Package::Source => {
            "Built from source: update with git pull and cargo build, or install a release package."
                .into()
        }
        update::Package::WindowsZip => {
            "The zip has no installer: a new version opens its download page.".into()
        }
        update::Package::Deb | update::Package::Rpm => {
            "Installing asks for your password (pkexec), like any system package.".into()
        }
        _ if !update::can_verify() => {
            "This build has no update key, so new versions open their download page.".into()
        }
        _ => "The new version installs in place; restart to use it.".into(),
    }
}

fn status_view(status: &Status) -> (String, Vec<Button>) {
    let check = || {
        Button::new("update-check")
            .label("Check Now")
            .icon(IconName::RefreshCw)
            .outline()
            .small()
            .on_click(|_, _, cx| update::check(true, cx))
    };
    match status {
        Status::Idle => ("Not checked yet.".into(), vec![check()]),
        Status::Checking => ("Checking…".into(), vec![check().disabled(true)]),
        Status::UpToDate => (
            format!(
                "{} {} is the latest version.",
                crate::APP_TITLE,
                crate::VERSION
            ),
            vec![check()],
        ),
        Status::Available(release) => {
            let page = release.page();
            let installs = release.asset.is_some() && update::can_verify();
            let install = Button::new("update-install")
                .label(if installs {
                    "Download and Install"
                } else {
                    "Download Page"
                })
                .primary()
                .small()
                .on_click(|_, window, cx| {
                    // The Windows installer needs Devixar closed.
                    if update::install_quits() && !saved_for_quitting(window, cx) {
                        return;
                    }
                    update::install(cx)
                });
            let notes = Button::new("update-notes")
                .label("Release Notes")
                .ghost()
                .small()
                .on_click(move |_, _, cx| cx.open_url(&page));
            // What it brings shows below, the width of the page.
            let text = format!("Version {} is available.", release.version);
            (text, vec![notes, install])
        }
        Status::Installing(release) => (format!("Installing {}…", release.version), vec![]),
        Status::Ready(release) => {
            let restart = Button::new("update-restart")
                .label("Restart Now")
                .primary()
                .small()
                .on_click(|_, window, cx| {
                    if saved_for_quitting(window, cx) {
                        update::restart(cx);
                    }
                });
            (
                format!("{} is installed. Restart to use it.", release.version),
                vec![restart],
            )
        }
        Status::Failed(err) => (format!("Could not update: {err}"), vec![check()]),
    }
}

/// Saves every window's files before Devixar quits for an update; false,
/// with the reason shown, when some could not be saved.
fn saved_for_quitting(window: &mut Window, cx: &mut App) -> bool {
    let unsaved = crate::app_root::save_everything(window, cx);
    if unsaved.is_empty() {
        return true;
    }
    window.push_notification(
        format!(
            "Not saved: {}. Save or close them first; a file that changed on disk asks in its tab.",
            unsaved.join(", ")
        ),
        cx,
    );
    false
}

#[cfg(test)]
mod tests {
    use super::{NoteBlock, note_blocks};

    #[test]
    fn release_notes_join_wrapped_lines() {
        let notes = "### Added\n\n- Settings → Extensions installs\n  from a [git URL](https://x.y) or a `folder`.\n- **Trusted** projects.\n\nA paragraph\nthat wraps.\n";
        assert_eq!(
            note_blocks(notes),
            vec![
                NoteBlock::Heading("Added".into()),
                NoteBlock::Bullet(
                    "Settings → Extensions installs from a git URL or a folder.".into()
                ),
                NoteBlock::Bullet("Trusted projects.".into()),
                NoteBlock::Text("A paragraph that wraps.".into()),
            ]
        );
    }
}
