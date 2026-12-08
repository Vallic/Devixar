//! Emmet abbreviations for HTML: `ul>li.item$*3` and Tab becomes the
//! markup, with tab stops in empty attributes and elements. The common
//! part of the syntax: tags, `#id`, `.class`, `[attr=value]`, `{text}`,
//! `>` (child), `+` (sibling), `^` (up a level), `*N`, `$` numbering,
//! `( )` groups, implied tags and `!` for an HTML5 page. No CSS.

/// The abbreviation that ends the text `before` the caret on its line: its
/// start in `before`. None when the caret is not after one (inside a tag,
/// or after a plain word that is no HTML tag).
pub fn extract(before: &str, after: &str) -> Option<usize> {
    // Only at the end of the line, or before markup.
    let rest = after.trim_start_matches([' ', '\t']);
    if !(rest.is_empty() || rest.starts_with('<')) {
        return None;
    }
    // Back to the space that starts it, not counting spaces in [ ] { }.
    let mut depth = 0i32;
    let mut start = 0;
    for (ix, c) in before.char_indices().rev() {
        match c {
            ']' | '}' | ')' => depth += 1,
            '[' | '{' | '(' => depth -= 1,
            ' ' | '\t' if depth <= 0 => {
                start = ix + 1;
                break;
            }
            _ => {}
        }
    }
    // After markup on the same line: from the end of the last tag.
    let candidate = &before[start..];
    if let Some(lt) = candidate.rfind('<') {
        let gt = candidate[lt..].find('>')?;
        start += lt + gt + 1;
    }
    let abbr = &before[start..];
    let first = abbr.chars().next()?;
    if !(first.is_ascii_alphabetic() || matches!(first, '.' | '#' | '[' | '{' | '(' | '!')) {
        return None;
    }
    let operators = abbr.contains(['.', '#', '>', '+', '*', '[', '{', '^', '(', '!']);
    if !operators && !TAGS.contains(&abbr) {
        return None;
    }
    Some(start)
}

/// The markup of an abbreviation, as snippet text (tab stops `$1`, …),
/// nested with tabs. None when it does not read.
pub fn expand(abbr: &str) -> Option<String> {
    if abbr == "!" {
        return Some(PAGE.to_string());
    }
    let mut parser = Parser {
        chars: abbr.chars().collect(),
        pos: 0,
        nodes: vec![Node::default()],
    };
    parser.sequence(0)?;
    if parser.pos != parser.chars.len() {
        return None;
    }
    // Multipliers multiply when nested: `li*1000>span*1000` would be a
    // million elements, written while the editor waits.
    if size(&parser.nodes, &parser.nodes[0].children) > MAX_ELEMENTS {
        return None;
    }
    let mut out = Out {
        text: String::new(),
        stop: 0,
    };
    let nodes = &parser.nodes;
    let inline = inline_list(nodes, &nodes[0].children, None);
    render_children(nodes, &nodes[0].children, "", None, None, inline, &mut out);
    Some(out.text)
}

/// The most elements an abbreviation expands to.
const MAX_ELEMENTS: usize = 10_000;

/// How many elements `children` stand for, repeats and descendants counted.
fn size(nodes: &[Node], children: &[usize]) -> usize {
    children.iter().fold(0usize, |total, &ix| {
        let node = &nodes[ix];
        let own = usize::from(!node.group);
        let one = own.saturating_add(size(nodes, &node.children));
        total.saturating_add(node.count.max(1).saturating_mul(one))
    })
}

const PAGE: &str = "<!DOCTYPE html>\n<html lang=\"${1:en}\">\n<head>\n\t<meta charset=\"UTF-8\">\n\t<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">\n\t<title>${2:Document}</title>\n</head>\n<body>\n\t$0\n</body>\n</html>";

/// Tags a plain word expands to; any other word stays a word.
const TAGS: &[&str] = &[
    "a",
    "abbr",
    "address",
    "area",
    "article",
    "aside",
    "audio",
    "b",
    "base",
    "blockquote",
    "body",
    "br",
    "button",
    "canvas",
    "caption",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "i",
    "iframe",
    "img",
    "input",
    "label",
    "legend",
    "li",
    "link",
    "main",
    "mark",
    "meta",
    "nav",
    "noscript",
    "ol",
    "optgroup",
    "option",
    "output",
    "p",
    "picture",
    "pre",
    "progress",
    "q",
    "s",
    "script",
    "section",
    "select",
    "slot",
    "small",
    "source",
    "span",
    "strong",
    "style",
    "sub",
    "summary",
    "sup",
    "svg",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "time",
    "title",
    "tr",
    "track",
    "u",
    "ul",
    "video",
    "wbr",
];

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

const INLINE: &[&str] = &[
    "a", "abbr", "b", "br", "button", "cite", "code", "em", "i", "img", "input", "label", "mark",
    "q", "s", "select", "small", "span", "strong", "sub", "sup", "textarea", "time", "u",
];

/// Attributes an element gets when the abbreviation names none of them.
fn default_attrs(tag: &str) -> &'static [(&'static str, &'static str)] {
    match tag {
        "a" => &[("href", "")],
        "img" => &[("src", ""), ("alt", "")],
        "link" => &[("rel", "stylesheet"), ("href", "")],
        "input" => &[("type", "text")],
        "form" => &[("action", "")],
        "label" => &[("for", "")],
        "iframe" => &[("src", "")],
        _ => &[],
    }
}

#[derive(Default)]
struct Node {
    tag: String,
    id: String,
    classes: Vec<String>,
    attrs: Vec<(String, Option<String>)>,
    text: Option<String>,
    count: usize,
    group: bool,
    parent: usize,
    children: Vec<usize>,
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    nodes: Vec<Node>,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn add(&mut self, parent: usize, mut node: Node) -> usize {
        node.parent = parent;
        self.nodes.push(node);
        let ix = self.nodes.len() - 1;
        self.nodes[parent].children.push(ix);
        ix
    }

    /// Items joined by `>`, `+` and `^`, up to `)` or the end.
    fn sequence(&mut self, top: usize) -> Option<()> {
        let mut parent = top;
        loop {
            let item = if self.peek() == Some('(') {
                self.pos += 1;
                let group = self.add(
                    parent,
                    Node {
                        group: true,
                        count: 1,
                        ..Node::default()
                    },
                );
                self.sequence(group)?;
                if self.peek() != Some(')') {
                    return None;
                }
                self.pos += 1;
                self.nodes[group].count = self.count()?;
                group
            } else {
                let node = self.element()?;
                self.add(parent, node)
            };
            match self.peek() {
                Some('>') => {
                    self.pos += 1;
                    parent = item;
                }
                Some('+') => self.pos += 1,
                Some('^') => {
                    while self.peek() == Some('^') {
                        self.pos += 1;
                        if parent != top {
                            parent = self.nodes[parent].parent;
                        }
                    }
                }
                Some(')') | None => return Some(()),
                Some(_) => return None,
            }
        }
    }

    fn count(&mut self) -> Option<usize> {
        if self.peek() != Some('*') {
            return Some(1);
        }
        self.pos += 1;
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        let n: usize = self.chars[start..self.pos]
            .iter()
            .collect::<String>()
            .parse()
            .ok()?;
        (1..=1000).contains(&n).then_some(n)
    }

    fn name(&mut self) -> String {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '$' | '@'))
        {
            self.pos += 1;
        }
        self.chars[start..self.pos].iter().collect()
    }

    fn until(&mut self, close: char) -> Option<String> {
        let start = self.pos;
        while self.peek()? != close {
            self.pos += 1;
        }
        let text = self.chars[start..self.pos].iter().collect();
        self.pos += 1;
        Some(text)
    }

    fn element(&mut self) -> Option<Node> {
        let mut node = Node {
            tag: self.name(),
            ..Node::default()
        };
        let mut any = !node.tag.is_empty();
        loop {
            match self.peek() {
                Some('#') => {
                    self.pos += 1;
                    node.id = self.name();
                }
                Some('.') => {
                    self.pos += 1;
                    let class = self.name();
                    if class.is_empty() {
                        return None;
                    }
                    node.classes.push(class);
                }
                Some('[') => {
                    self.pos += 1;
                    let inside = self.until(']')?;
                    node.attrs.extend(attributes(&inside));
                }
                Some('{') => {
                    self.pos += 1;
                    node.text = Some(self.until('}')?);
                }
                _ => break,
            }
            any = true;
        }
        if !any {
            return None;
        }
        node.count = self.count()?;
        Some(node)
    }
}

/// `href="x y" title=t disabled`
fn attributes(text: &str) -> Vec<(String, Option<String>)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i] == ' ' {
            i += 1;
        }
        let start = i;
        while i < chars.len() && !matches!(chars[i], '=' | ' ') {
            i += 1;
        }
        if i == start {
            break;
        }
        let name: String = chars[start..i].iter().collect();
        let mut value = None;
        if chars.get(i) == Some(&'=') {
            i += 1;
            if let Some(&quote @ ('"' | '\'')) = chars.get(i) {
                let end = (i + 1..chars.len())
                    .find(|&j| chars[j] == quote)
                    .unwrap_or(chars.len());
                value = Some(chars[i + 1..end].iter().collect());
                i = end + 1;
            } else {
                let end = (i..chars.len())
                    .find(|&j| chars[j] == ' ')
                    .unwrap_or(chars.len());
                value = Some(chars[i..end].iter().collect());
                i = end;
            }
        }
        out.push((name, value));
    }
    out
}

struct Out {
    text: String,
    stop: u32,
}

impl Out {
    fn stop(&mut self) -> String {
        self.stop += 1;
        format!("${}", self.stop)
    }
}

/// `$`, `$$`, … become the number, padded to as many digits.
fn number(text: &str, n: Option<usize>) -> String {
    let Some(n) = n else {
        return text.to_string();
    };
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$' {
            let mut width = 1;
            while chars.peek() == Some(&'$') {
                chars.next();
                width += 1;
            }
            out.push_str(&format!("{n:0width$}"));
        } else {
            out.push(c);
        }
    }
    out
}

/// Literal text in snippet syntax.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('$', "\\$")
        .replace('}', "\\}")
}

/// The tag an element without one gets inside `parent`.
fn implied(parent: Option<&str>) -> &'static str {
    match parent {
        Some("ul" | "ol") => "li",
        Some("table" | "tbody" | "thead" | "tfoot") => "tr",
        Some("tr") => "td",
        Some("select" | "optgroup") => "option",
        Some(tag) if INLINE.contains(&tag) => "span",
        _ => "div",
    }
}

/// Whether a list of siblings fits on one line: inline leaves only.
fn inline_list(nodes: &[Node], list: &[usize], parent: Option<&str>) -> bool {
    list.iter().all(|&ix| {
        let node = &nodes[ix];
        if node.group {
            return inline_list(nodes, &node.children, parent);
        }
        let text_only = node.tag.is_empty()
            && node.id.is_empty()
            && node.classes.is_empty()
            && node.attrs.is_empty()
            && node.text.is_some();
        let tag = if node.tag.is_empty() {
            implied(parent)
        } else {
            node.tag.as_str()
        };
        node.children.is_empty() && (text_only || INLINE.contains(&tag))
    })
}

fn render_element(
    nodes: &[Node],
    ix: usize,
    tag: &str,
    indent: &str,
    n: Option<usize>,
    out: &mut Out,
) {
    let node = &nodes[ix];
    let text_only = node.tag.is_empty()
        && node.id.is_empty()
        && node.classes.is_empty()
        && node.attrs.is_empty()
        && node.text.is_some();
    if text_only {
        out.text.push_str(&escape(&number(
            node.text.as_deref().unwrap_or_default(),
            n,
        )));
        return;
    }
    let tag = number(tag, n);
    out.text.push('<');
    out.text.push_str(&tag);
    let mut attrs: Vec<(String, Option<String>)> = Vec::new();
    if !node.id.is_empty() {
        attrs.push(("id".into(), Some(number(&node.id, n))));
    }
    if !node.classes.is_empty() {
        let classes: Vec<String> = node.classes.iter().map(|c| number(c, n)).collect();
        attrs.push(("class".into(), Some(classes.join(" "))));
    }
    for (name, value) in default_attrs(&tag) {
        if !node.attrs.iter().any(|(given, _)| given == name) {
            attrs.push((
                name.to_string(),
                (!value.is_empty()).then(|| value.to_string()),
            ));
        }
    }
    for (name, value) in &node.attrs {
        attrs.push((number(name, n), value.as_deref().map(|v| number(v, n))));
    }
    for (name, value) in attrs {
        let value = match value {
            Some(value) => escape(&value),
            None => out.stop(),
        };
        out.text.push_str(&format!(" {name}=\"{value}\""));
    }
    out.text.push('>');
    if VOID.contains(&tag.as_str()) {
        return;
    }
    if let Some(text) = &node.text {
        out.text.push_str(&escape(&number(text, n)));
    }
    if !node.children.is_empty() {
        let inline = inline_list(nodes, &node.children, Some(&tag));
        if inline {
            render_children(nodes, &node.children, indent, Some(&tag), n, true, out);
        } else {
            let inner = format!("{indent}\t");
            out.text.push('\n');
            out.text.push_str(&inner);
            render_children(nodes, &node.children, &inner, Some(&tag), n, false, out);
            out.text.push('\n');
            out.text.push_str(indent);
        }
    } else if node.text.is_none() {
        let stop = out.stop();
        out.text.push_str(&stop);
    }
    out.text.push_str(&format!("</{tag}>"));
}

/// Siblings, each as often as `*N` says, on one line or one per line.
/// `n` is the number `$` stands for, from the nearest repeated ancestor.
fn render_children(
    nodes: &[Node],
    children: &[usize],
    indent: &str,
    parent: Option<&str>,
    n: Option<usize>,
    inline: bool,
    out: &mut Out,
) {
    let mut first = true;
    for &child in children {
        let node = &nodes[child];
        let count = node.count.max(1);
        for i in 1..=count {
            let m = if count > 1 { Some(i) } else { n };
            if !first && !inline {
                out.text.push('\n');
                out.text.push_str(indent);
            }
            first = false;
            if node.group {
                render_children(nodes, &node.children, indent, parent, m, inline, out);
            } else {
                let tag = if node.tag.is_empty() {
                    implied(parent).to_string()
                } else {
                    node.tag.clone()
                };
                render_element(nodes, child, &tag, indent, m, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{expand, extract};

    #[test]
    fn refuses_what_would_be_too_many_elements() {
        assert!(expand("ul>li*1000>span*1000>b*100").is_none());
        // 1 + 100 × (1 + 98) = 9,901 elements.
        assert!(expand("ul>li*100>span*98").is_some());
        assert!(expand("(div>p*100)*101").is_none());
    }

    #[test]
    fn expands_tags_classes_and_children() {
        assert_eq!(expand("div").as_deref(), Some("<div>$1</div>"));
        assert_eq!(
            expand("div#main.box.wide").as_deref(),
            Some("<div id=\"main\" class=\"box wide\">$1</div>")
        );
        assert_eq!(
            expand("ul>li.item$*3").as_deref(),
            Some(
                "<ul>\n\t<li class=\"item1\">$1</li>\n\t<li class=\"item2\">$2</li>\n\t<li class=\"item3\">$3</li>\n</ul>"
            )
        );
        assert_eq!(expand("a").as_deref(), Some("<a href=\"$1\">$2</a>"));
        assert_eq!(
            expand("img").as_deref(),
            Some("<img src=\"$1\" alt=\"$2\">")
        );
    }

    #[test]
    fn expands_siblings_climbing_groups_and_text() {
        assert_eq!(
            expand("p>a+span").as_deref(),
            Some("<p><a href=\"$1\">$2</a><span>$3</span></p>")
        );
        assert_eq!(
            expand("div>p^footer").as_deref(),
            Some("<div>\n\t<p>$1</p>\n</div>\n<footer>$2</footer>")
        );
        assert_eq!(
            expand("(dt+dd)*2").as_deref(),
            Some("<dt>$1</dt>\n<dd>$2</dd>\n<dt>$3</dt>\n<dd>$4</dd>")
        );
        assert_eq!(
            expand("p{Price: $5}").as_deref(),
            Some("<p>Price: \\$5</p>")
        );
        assert_eq!(
            expand("input[type=email name=\"e mail\" required]").as_deref(),
            Some("<input type=\"email\" name=\"e mail\" required=\"$1\">")
        );
        assert_eq!(
            expand(".card").as_deref(),
            Some("<div class=\"card\">$1</div>")
        );
        assert_eq!(
            expand("table>.row>.cell").as_deref(),
            Some(
                "<table>\n\t<tr class=\"row\">\n\t\t<td class=\"cell\">$1</td>\n\t</tr>\n</table>"
            )
        );
        assert!(expand("!").unwrap().starts_with("<!DOCTYPE html>"));
    }

    #[test]
    fn rejects_what_does_not_read() {
        assert_eq!(expand("div>"), None);
        assert_eq!(expand("(div"), None);
        assert_eq!(expand("div*0"), None);
        assert_eq!(expand("p{open"), None);
    }

    #[test]
    fn finds_the_abbreviation_before_the_caret() {
        assert_eq!(extract("  ul>li*3", ""), Some(2));
        assert_eq!(extract("<div>ul>li", "</div>"), Some(5));
        assert_eq!(extract("x div[title=\"a b\"]", ""), Some(2));
        // A plain word that is no tag, inside a tag, or mid-line text.
        assert_eq!(extract("hello", ""), None);
        assert_eq!(extract("<div class=\"a.b", "\">"), None);
        assert_eq!(extract("{{ item.name", " }}"), None);
        assert_eq!(extract("price $5", ""), None);
    }
}
