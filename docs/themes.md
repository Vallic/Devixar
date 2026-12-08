# Themes

## Light and dark

The UI has a light and a dark theme, following the desktop or fixed:

```toml
theme = "system"          # "system", "dark" or "light"
```

## Interface themes

The interface theme colors everything but the code: panels, tabs, lists,
buttons, the project tree's Git colors and the terminal. Devixar's own is
built in; yours are listed next to it in Settings → Appearance →
Interface theme:

```toml
ui_theme = "Devixar"      # or the name of one of your themes
```

## Syntax color schemes

Built in: Devixar, One, GitHub, Solarized, Gruvbox, Catppuccin, Tokyo Night,
Dracula and Nord. A family name follows the light or dark mode; a full name
such as "Gruvbox Dark" is fixed:

```toml
syntax_theme = "Devixar"
```

Find Action → "Syntax Theme…" is a quick way to try the schemes.

## Fonts

Settings → Appearance → Fonts has a list for the interface font and one
for the editor font (the terminal uses the editor's): the fonts installed on
your computer, with a search field. Fonts without letters, such as emoji and
symbol fonts, are left out. The editor's list has the monospace fonts first.
Default, at the top of each list, goes back to Devixar's own choice. A font
installed while Devixar runs is listed after a restart.

In `settings.toml` the two are font family names:

```toml
mono_font = ""            # empty: JetBrains Mono when installed, else the system's monospace font
ui_font = ""              # empty: Inter or the system font, with a real bold
editor_font_size = 14.0
```

On Linux, bold text needs an interface font with a bold font file of its
own: Devixar's graphics library draws a variable font (Adwaita Sans, the
Noto Sans and Cantarell variable fonts) only at its regular weight. The
interface font list marks the fonts without one "no bold". With `ui_font`
empty, Devixar uses Inter or the desktop's sans font only when it has such a
bold, and otherwise the first installed of Cantarell, Open Sans, Noto Sans,
Source Sans 3, Fira Sans, IBM Plex Sans, Roboto, Lato, Ubuntu, Liberation
Sans and DejaVu Sans that has one. A font you set is used as it is.

These are all in [`settings.toml`](settings.md), or in Settings →
Appearance. A theme and fonts can also be [imported](import.md) from
JetBrains IDEs and VS Code.

## Your own syntax themes

Put them in `~/.config/devixar/themes/` (Find Action → "Open Themes
Folder"). A `.toml` file uses the palette format of the built-in
[`assets/themes/syntax.toml`](../assets/themes/syntax.toml):

```toml
[[theme]]
name = "Paper Light"      # "Paper" is the family; add a "Paper Dark" too
mode = "light"
background = "#FFFFFF"
foreground = "#222222"
comment = "#8A8A8A"
keyword = "#AA3731"
string = "#448C27"
# also: current_line, line_number, number, type, function, constant,
# property, tag, attribute, operator, escape, regex, title, link
```

A GPUI Kit or Zed-style `.json` theme works as well; its `highlight` section
is used for the syntax colors.

## Your own interface themes

Find Action → "Create Theme…" (or Settings → Appearance → Create Theme…)
writes `~/.config/devixar/themes/my-theme.json` with a light and a dark
variant, filled with Devixar's colors and your current syntax scheme, and
opens it. Change what you like; Devixar applies the file when you save it.

```json
{
  "name": "My Theme",
  "themes": [
    {
      "name": "My Theme Dark",
      "mode": "dark",
      "colors": { "background": "#16181d", "git.modified": "#6ea8fe", "...": "..." },
      "highlight": { "...": "..." }
    }
  ]
}
```

A key you leave out keeps Devixar's color for that mode, so a theme can be
a handful of lines. A file with only a dark variant is used in both modes.
A `highlight` section brings the theme's own syntax colors; with
`syntax_theme` left at "Devixar" they are used, any other `syntax_theme`
wins over them.

### Color keys

GPUI Kit's keys, which Zed-style themes use too:

- **Base:** `background`, `foreground`, `border`, `ring`, `caret`,
  `selection.background`, `overlay`, `shadow`, `link`, `link.hover`,
  `link.active`, `muted.background`, `muted.foreground`,
  `accent.background`, `accent.foreground`, `input.border`, `drag.border`,
  `drop_target.background`, `window.border`, `radius`, `radius.lg`,
  `window.radius`.
- **Fonts:** `font.family`, `font.size`, `mono_font.family`, `mono_font.size`.
- **Primary, secondary and states:** `primary.*`, `secondary.*`,
  `danger.*`, `warning.*`, `info.*`, `success.*`, each with `background`,
  `foreground`, `hover.background`, `active.background`.
- **Buttons:** `button.background`, `button.foreground`,
  `button.hover.background`, `button.active.background`, and the same under
  `button.primary`, `button.secondary`, `button.danger`, `button.warning`,
  `button.info` and `button.success`.
- **Window parts:** `title_bar.background`, `title_bar.border`,
  `status_bar.background`, `status_bar.border`, `sidebar.background`,
  `sidebar.foreground`, `sidebar.border`, `sidebar.accent.background`,
  `sidebar.accent.foreground`, `sidebar.primary.background`,
  `sidebar.primary.foreground`, `popover.background`, `popover.foreground`.
- **Tabs:** `tab.background`, `tab.foreground`, `tab.active.background`,
  `tab.active.foreground`, `tab_bar.background`,
  `tab_bar.segmented.background`.
- **Lists and tables:** `list.background`, `list.even.background`,
  `list.head.background`, `list.hover.background`,
  `list.active.background`, `list.active.border`,
  `list.highlight.foreground`, `table.*` (`background`, `even.background`,
  `head.background`, `head.foreground`, `hover.background`,
  `active.background`, `active.border`, `row.border`, `foot.background`,
  `foot.foreground`).
- **Controls:** `scrollbar.background`, `scrollbar.thumb.background`,
  `scrollbar.thumb.hover.background`, `switch.background`,
  `switch.thumb.background`, `slider.background`, `slider.thumb.background`,
  `progress.bar.background`, `skeleton.background`, `accordion.background`,
  `group_box.background`, `group_box.foreground`,
  `group_box.title.foreground`, `description_list.label.background`,
  `description_list.label.foreground`.
- **Palette:** `base.red`, `base.green`, `base.blue`, `base.yellow`,
  `base.magenta`, `base.cyan`, each also `.light`; `chart.1` to `chart.5`,
  `chart.grid`, `chart.bullish`, `chart.bearish`.

Devixar's own keys:

- **Git** (project tree and Git window): `git.modified`, `git.added`,
  `git.untracked`, `git.deleted`, `git.renamed`, `git.conflict`,
  `git.ignored`.
- **Terminal:** `terminal.background`, `terminal.foreground`, and the 16
  ANSI colors `terminal.ansi.black`, `red`, `green`, `yellow`, `blue`,
  `magenta`, `cyan`, `white`, and `bright_black` to `bright_white`.
  Without `terminal.background` the terminal uses `background`.

Colors are `#rrggbb` or `#rrggbbaa`.
