//! Settings → About: version, updates, links, who uses Devixar, and the
//! open-source licenses.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::setting::{SettingField, SettingGroup, SettingItem, SettingPage};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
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
];

fn link_button(id: &'static str, label: &'static str, url: String) -> Button {
    Button::new(id)
        .label(label)
        .icon(IconName::ExternalLink)
        .outline()
        .small()
        .on_click(move |_, _, _| crate::platform::open(&url))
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

fn updates_group(_cx: &App) -> SettingGroup {
    crate::settings_view::section("Updates").items([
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
    ])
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
                .on_click(|_, _, cx| update::install(cx));
            let notes = Button::new("update-notes")
                .label("Release Notes")
                .ghost()
                .small()
                .on_click(move |_, _, _| crate::platform::open(&page));
            // Markdown headings read as plain lines here.
            let summary: Vec<&str> = release
                .notes
                .lines()
                .map(|l| l.trim().trim_start_matches('#').trim())
                .filter(|l| !l.is_empty())
                .take(6)
                .collect();
            let text = if summary.is_empty() {
                format!("Version {} is available.", release.version)
            } else {
                format!(
                    "Version {} is available:\n{}",
                    release.version,
                    summary.join("\n")
                )
            };
            (text, vec![notes, install])
        }
        Status::Installing(release) => (format!("Installing {}…", release.version), vec![]),
        Status::Ready(release) => {
            let restart = Button::new("update-restart")
                .label("Restart Now")
                .primary()
                .small()
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(crate::editor::SaveAll), cx);
                    update::restart(cx);
                });
            (
                format!("{} is installed. Restart to use it.", release.version),
                vec![restart],
            )
        }
        Status::Failed(err) => (format!("Could not update: {err}"), vec![check()]),
    }
}
