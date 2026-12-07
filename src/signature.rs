//! Parameter Info (Ctrl+P): the signature of the call the caret is in, its
//! current parameter marked, just above the caret line. From the language
//! server's signature help; opened by `(`, `,` and Ctrl+P, kept up to date as
//! the caret moves, closed by Escape or by leaving the call.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::EditorState;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use lsp_types as lsp;

/// One signature (a function may have several): its label and, in it, the
/// parameter the caret is at.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub label: String,
    pub parameter: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Signature {
    pub lines: Vec<Line>,
    /// The signature that fits the call best.
    pub active: usize,
}

impl Signature {
    pub fn from_lsp(help: lsp::SignatureHelp) -> Option<Self> {
        if help.signatures.is_empty() {
            return None;
        }
        let active = (help.active_signature.unwrap_or(0) as usize).min(help.signatures.len() - 1);
        let lines = help
            .signatures
            .iter()
            .map(|signature| {
                let index = signature
                    .active_parameter
                    .or(help.active_parameter)
                    .map(|p| p as usize);
                let parameter = index
                    .and_then(|ix| signature.parameters.as_ref()?.get(ix))
                    .and_then(|p| parameter_range(&signature.label, &p.label));
                Line {
                    label: signature.label.clone(),
                    parameter,
                }
            })
            .collect();
        Some(Self { lines, active })
    }
}

/// Where a parameter is in its signature's label: given as its text (found
/// after the opening parenthesis) or as UTF-16 offsets.
fn parameter_range(label: &str, parameter: &lsp::ParameterLabel) -> Option<Range<usize>> {
    match parameter {
        lsp::ParameterLabel::Simple(text) if !text.is_empty() => {
            let from = label.find('(').map_or(0, |i| i + 1);
            let start = from + label[from..].find(text.as_str())?;
            Some(start..start + text.len())
        }
        lsp::ParameterLabel::Simple(_) => None,
        lsp::ParameterLabel::LabelOffsets([start, end]) => {
            let byte = |units: u32| {
                let mut seen = 0;
                for (ix, ch) in label.char_indices() {
                    if seen >= units {
                        return Some(ix);
                    }
                    seen += ch.len_utf16() as u32;
                }
                (seen >= units).then_some(label.len())
            };
            let (start, end) = (byte(*start)?, byte(*end)?);
            (start < end).then_some(start..end)
        }
    }
}

/// The popup, for the editor holding `state`.
pub fn popup(signature: Rc<Signature>, state: WeakEntity<EditorState>) -> impl IntoElement {
    deferred(AboveCaret {
        state,
        build: Box::new(move |_, cx| render(&signature, cx)),
        content: None,
    })
    .with_priority(1)
}

fn render(signature: &Signature, cx: &mut App) -> AnyElement {
    let theme = cx.theme();
    let (muted, accent) = (theme.muted_foreground, theme.blue);
    let mut lines = signature.lines.iter().enumerate().collect::<Vec<_>>();
    // The best fit first, as JetBrains IDEs list them.
    lines.sort_by_key(|(ix, _)| *ix != signature.active);
    v_flex()
        .id("parameter-info")
        .max_w(px(720.))
        .px_2()
        .py_1()
        .gap_0p5()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .shadow_md()
        .font_family(theme.mono_font_family.clone())
        .text_size(theme.mono_font_size * 0.9)
        .children(lines.into_iter().map(|(ix, line)| {
            let label = if line.label.is_empty() {
                "<no parameters>".to_string()
            } else {
                line.label.clone()
            };
            let highlights = line.parameter.clone().map(|range| {
                (
                    range,
                    HighlightStyle {
                        color: Some(accent),
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    },
                )
            });
            div()
                .when(ix != signature.active, |this| this.text_color(muted))
                .child(StyledText::new(label).with_highlights(highlights))
        }))
        .into_any_element()
}

type Build = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// Lays its content out just above the caret line of the editor, from the
/// geometry of the frame being drawn (so inside `deferred`, after the editor's
/// own prepaint); below the line when there is no room above. Nothing while the
/// caret is scrolled out of view.
struct AboveCaret {
    state: WeakEntity<EditorState>,
    build: Build,
    content: Option<AnyElement>,
}

impl Element for AboveCaret {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(Style::default(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.content = None;
        let Some(geometry) = self
            .state
            .upgrade()
            .and_then(|state| state.read(cx).prepaint_caret_geometry())
        else {
            return;
        };
        let caret = geometry.cursor_bounds();
        let top = caret.origin.y + geometry.scroll_offset().y;
        let line = geometry.line_height();
        let input = geometry.input_bounds();
        if top + line <= input.top() || top >= input.bottom() {
            return;
        }
        let mut content = (self.build)(window, cx);
        let viewport = window.viewport_size();
        let size = content.layout_as_root(
            Size {
                width: AvailableSpace::Definite(viewport.width),
                height: AvailableSpace::Definite(viewport.height),
            },
            window,
            cx,
        );
        let gap = px(3.);
        let y = if top - gap - size.height >= input.top() {
            top - gap - size.height
        } else {
            top + line + gap
        };
        let x = (caret.origin.x - px(8.))
            .min(viewport.width - size.width)
            .max(px(0.));
        content.prepaint_at(point(x, y), window, cx);
        self.content = Some(content);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(content) = self.content.as_mut() {
            content.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Line, Signature, parameter_range};
    use lsp_types as lsp;

    #[test]
    fn the_current_parameter_is_found_in_the_label() {
        let help = lsp::SignatureHelp {
            signatures: vec![lsp::SignatureInformation {
                label: "set(string $name, mixed $value): static".into(),
                documentation: None,
                parameters: Some(vec![
                    lsp::ParameterInformation {
                        label: lsp::ParameterLabel::Simple("string $name".into()),
                        documentation: None,
                    },
                    lsp::ParameterInformation {
                        label: lsp::ParameterLabel::Simple("mixed $value".into()),
                        documentation: None,
                    },
                ]),
                active_parameter: None,
            }],
            active_signature: Some(0),
            active_parameter: Some(1),
        };
        let signature = Signature::from_lsp(help).unwrap();
        let line = &signature.lines[0];
        assert_eq!(&line.label[line.parameter.clone().unwrap()], "mixed $value");
        assert!(
            Signature::from_lsp(lsp::SignatureHelp {
                signatures: vec![],
                active_signature: None,
                active_parameter: None
            })
            .is_none()
        );
    }

    #[test]
    fn offsets_count_utf16_units() {
        // "é" is one unit, "🎉" two.
        let label = "f(é: i32, 🎉: str)";
        let range = parameter_range(label, &lsp::ParameterLabel::LabelOffsets([10, 17])).unwrap();
        assert_eq!(&label[range], "🎉: str");
        // A name that also appears before the parenthesis is looked for after it.
        let range =
            parameter_range("id(int $id)", &lsp::ParameterLabel::Simple("id".into())).unwrap();
        assert_eq!(range, 8..10);
        let _ = Line {
            label: String::new(),
            parameter: None,
        };
    }
}
