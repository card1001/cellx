//! A small XML tree that can be changed and written back, for parts of an xlsx
//! file CellX edits in place: everything not touched keeps its text as it was.
//!
//! Text, comments and attribute values stay as the file spells them. The input
//! must be well formed (read it with `roxmltree` first).

use crate::ooxml::esc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Node {
    /// Text, a comment, CDATA or a processing instruction, as written.
    Raw(String),
    El(El),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct El {
    /// With its prefix, as written.
    pub name: String,
    /// Values as written (escaped).
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<Node>,
}

fn unescape(s: &str) -> String {
    quick_xml::escape::unescape(s).map(|s| s.into_owned()).unwrap_or_else(|_| s.to_string())
}

impl El {
    pub fn local(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(&self.name)
    }

    pub fn is(&self, local: &str) -> bool {
        self.local() == local
    }

    pub fn els(&self) -> impl DoubleEndedIterator<Item = &El> {
        self.kids.iter().filter_map(|k| match k {
            Node::El(e) => Some(e),
            Node::Raw(_) => None,
        })
    }

    pub fn els_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut El> {
        self.kids.iter_mut().filter_map(|k| match k {
            Node::El(e) => Some(e),
            Node::Raw(_) => None,
        })
    }

    pub fn child(&self, local: &str) -> Option<&El> {
        self.els().find(|e| e.is(local))
    }

    pub fn child_mut(&mut self, local: &str) -> Option<&mut El> {
        self.els_mut().find(|e| e.is(local))
    }

    /// The element down a path of children.
    pub fn at(&self, path: &[&str]) -> Option<&El> {
        path.iter().try_fold(self, |e, p| e.child(p))
    }

    pub fn attr(&self, name: &str) -> Option<String> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| unescape(v))
    }

    pub fn set_attr(&mut self, name: &str, value: &str) {
        match self.attrs.iter_mut().find(|(n, _)| n == name) {
            Some((_, v)) => *v = esc(value),
            None => self.attrs.push((name.to_string(), esc(value))),
        }
    }

    pub fn child_val(&self, local: &str) -> Option<String> {
        self.child(local)?.attr("val")
    }

    pub fn text(&self) -> String {
        self.kids
            .iter()
            .map(|k| match k {
                Node::Raw(t) if t.starts_with("<!--") || t.starts_with("<?") => String::new(),
                Node::Raw(t) => match t.strip_prefix("<![CDATA[").and_then(|t| t.strip_suffix("]]>")) {
                    Some(t) => t.to_string(),
                    None => unescape(t),
                },
                Node::El(_) => String::new(),
            })
            .collect()
    }

    pub fn set_text(&mut self, text: &str) {
        self.kids = vec![Node::Raw(esc(text))];
    }

    pub fn remove(&mut self, local: &str) {
        self.kids.retain(|k| !matches!(k, Node::El(e) if e.is(local)));
    }

    pub fn retain_els(&mut self, keep: impl Fn(&El) -> bool) {
        self.kids.retain(|k| match k {
            Node::El(e) => keep(e),
            Node::Raw(_) => true,
        });
    }

    /// Adds a child where `order`, the schema's sequence, has it: after its
    /// equals and before the first child that comes later.
    pub fn insert(&mut self, new: El, order: &[&str]) {
        let rank = |e: &El| order.iter().position(|n| *n == e.local());
        let Some(mine) = rank(&new) else {
            debug_assert!(false, "{} has no place in {}", new.name, self.name);
            return;
        };
        let at = self.kids.iter().position(|k| matches!(k, Node::El(e) if rank(e).is_some_and(|r| r > mine)));
        self.kids.insert(at.unwrap_or(self.kids.len()), Node::El(new));
    }

    /// In the place of the child of the same name, or where `order` has it.
    pub fn put(&mut self, new: El, order: &[&str]) {
        match self.kids.iter().position(|k| matches!(k, Node::El(e) if e.local() == new.local())) {
            Some(i) => self.kids[i] = Node::El(new),
            None => self.insert(new, order),
        }
    }

    /// Every element below this one, parents first.
    pub fn walk_mut(&mut self, f: &mut impl FnMut(&mut El)) {
        for e in self.els_mut() {
            f(e);
            e.walk_mut(f);
        }
    }

    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a El)) {
        for e in self.els() {
            f(e);
            e.walk(f);
        }
    }

    pub fn write(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.name);
        for (n, v) in &self.attrs {
            out.push(' ');
            out.push_str(n);
            out.push_str("=\"");
            out.push_str(&v.replace('"', "&quot;"));
            out.push('"');
        }
        if self.kids.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for k in &self.kids {
            match k {
                Node::Raw(t) => out.push_str(t),
                Node::El(e) => e.write(out),
            }
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }
}

/// What comes before the root element, and the root.
pub(crate) fn parse(xml: &str) -> Option<(String, El)> {
    let mut prolog = String::new();
    let mut open: Vec<El> = Vec::new();
    let mut i = 0;
    while i < xml.len() {
        let rest = &xml[i..];
        // Markup that is kept as it is, and text.
        let verbatim = if !rest.starts_with('<') {
            Some(rest.find('<').unwrap_or(rest.len()))
        } else if rest.starts_with("<!--") {
            Some(rest.find("-->")? + 3)
        } else if rest.starts_with("<![CDATA[") {
            Some(rest.find("]]>")? + 3)
        } else if rest.starts_with("<?") {
            Some(rest.find("?>")? + 2)
        } else if rest.starts_with("<!") {
            return None;
        } else {
            None
        };
        if let Some(n) = verbatim {
            match open.last_mut() {
                Some(e) => e.kids.push(Node::Raw(rest[..n].to_string())),
                None => prolog.push_str(&rest[..n]),
            }
            i += n;
            continue;
        }
        let mut quote = None;
        let end = rest.char_indices().find(|(_, c)| match quote {
            Some(q) => {
                if *c == q {
                    quote = None;
                }
                false
            }
            None => {
                if matches!(c, '"' | '\'') {
                    quote = Some(*c);
                }
                *c == '>'
            }
        })?.0;
        i += end + 1;
        let tag = &rest[1..end];
        let done = if tag.starts_with('/') {
            open.pop()?
        } else {
            let (tag, empty) = match tag.strip_suffix('/') {
                Some(t) => (t, true),
                None => (tag, false),
            };
            let e = start_tag(tag)?;
            if !empty {
                open.push(e);
                continue;
            }
            e
        };
        match open.last_mut() {
            Some(parent) => parent.kids.push(Node::El(done)),
            // The root is closed; only comments and white space can follow.
            None => return Some((prolog, done)),
        }
    }
    None
}

fn start_tag(tag: &str) -> Option<El> {
    let split = tag.find(|c: char| c.is_whitespace()).unwrap_or(tag.len());
    let mut e = El { name: tag[..split].to_string(), ..El::default() };
    let mut rest = tag[split..].trim();
    while !rest.is_empty() {
        let eq = rest.find('=')?;
        let name = rest[..eq].trim().to_string();
        let value = rest[eq + 1..].trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let close = value[1..].find(quote)? + 1;
        e.attrs.push((name, value[1..close].to_string()));
        rest = value[close + 1..].trim_start();
    }
    Some(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_is_written_as_it_was_read() {
        let xml = r#"<?xml version="1.0"?><c:a xmlns:c="u" x="a &gt; &quot;b&quot;"><!-- <no> --><c:b val="1"/> t &amp; <![CDATA[<z>]]><c:d>é</c:d></c:a>"#;
        let (prolog, root) = parse(xml).unwrap();
        let mut out = prolog;
        root.write(&mut out);
        assert_eq!(out, xml);
        assert_eq!(root.attr("x").unwrap(), "a > \"b\"");
        assert_eq!(root.text(), " t & <z>");
        assert_eq!(root.child_val("b").as_deref(), Some("1"));
    }

    #[test]
    fn children_go_where_the_schema_has_them() {
        let (_, mut root) = parse("<r><a/><c/><c/><x/><e/></r>").unwrap();
        let order = ["a", "b", "c", "d", "e"];
        let new = |n: &str| El { name: n.into(), ..El::default() };
        for n in ["d", "b", "c"] {
            root.insert(new(n), &order);
        }
        let names: Vec<&str> = root.els().map(|e| e.local()).collect();
        assert_eq!(names, ["a", "b", "c", "c", "x", "c", "d", "e"]);
        assert!(parse("<!DOCTYPE a><a/>").is_none());
    }
}
