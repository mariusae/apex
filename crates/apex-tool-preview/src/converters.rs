//! Preview (WEB.md §3): a file shown as a page by piping it through a
//! converter, a command reading the source on stdin and writing HTML
//! on stdout, named by extension in the settings (`Preview.md`). Some
//! extensions have a converter unless a setting says otherwise; an
//! empty setting turns one off.

use std::collections::BTreeSet;

use apex_core::state::Meta;
use apex_core::SERVER;

/// What converts an extension when no setting names one.
pub const DEFAULTS: &[(&str, &str)] = &[("md", "apex md"), ("markdown", "apex md"), ("html", "cat"), ("htm", "cat"), ("svg", "cat")];

/// The converter for files with extension `ext`: the session's setting,
/// else any attachment's (an attach script's), else the default; none
/// when nothing names one, or a setting is empty.
pub fn converter(meta: &Meta, ext: &str) -> Option<String> {
    let key = format!("Preview.{}", ext.to_lowercase());
    let owners = std::iter::once(SERVER).chain(meta.settings.keys().copied().filter(|a| *a != SERVER));
    for owner in owners {
        if let Some(v) = meta.settings.get(&owner).and_then(|m| m.get(&key)) {
            return if v.trim().is_empty() { None } else { Some(v.clone()) };
        }
    }
    DEFAULTS.iter().find(|(e, _)| *e == ext.to_lowercase()).map(|(_, c)| c.to_string())
}

/// Is a file with extension `ext` markdown as apex reads it: its
/// converter the default's, not one a setting names. Such a file `View`
/// can draw as a document; another converter's page is its own to make.
pub fn markdown(meta: &Meta, ext: &str) -> bool {
    let ext = ext.to_lowercase();
    matches!(ext.as_str(), "md" | "markdown") && converter(meta, &ext).as_deref() == DEFAULTS.iter().find(|(e, _)| *e == ext).map(|(_, c)| *c)
}

/// Every extension a converter exists for: what Preview is offered on.
pub fn exts(meta: &Meta) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = DEFAULTS.iter().map(|(e, _)| e.to_string()).collect();
    for m in meta.settings.values() {
        out.extend(m.keys().filter_map(|k| k.strip_prefix("Preview.")).filter(|e| !e.is_empty()).map(|e| e.to_lowercase()));
    }
    out.retain(|e| converter(meta, e).is_some());
    out
}

/// The `-file` pattern of a Preview rule for an extension, and back.
pub fn pattern_of_ext(ext: &str) -> String {
    format!("(?i)\\.{}$", regex_escape(ext))
}

/// (Only of a pattern `pattern_of_ext` writes: another rule's, the
/// default's `(?i)\.(md|markdown|html?|svg)$` say, names no extension.)
pub fn ext_of_pattern(p: &str) -> Option<String> {
    let ext = p.strip_prefix("(?i)\\.").and_then(|r| r.strip_suffix('$')).map(regex_unescape)?;
    (pattern_of_ext(&ext) == p).then_some(ext)
}

pub fn regex_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if !c.is_ascii_alphanumeric() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn regex_unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AttachmentId;

    #[test]
    fn converters_come_from_settings_then_defaults() {
        let mut meta = Meta::default();
        assert_eq!(converter(&meta, "md").as_deref(), Some("apex md"));
        assert_eq!(converter(&meta, "MD").as_deref(), Some("apex md"));
        assert_eq!(converter(&meta, "rst"), None);
        meta.settings.entry(AttachmentId(7)).or_default().insert("Preview.rst".into(), "pandoc -f rst -t html5".into());
        assert_eq!(converter(&meta, "rst").as_deref(), Some("pandoc -f rst -t html5"));
        meta.settings.entry(SERVER).or_default().insert("Preview.md".into(), "".into());
        assert_eq!(converter(&meta, "md"), None);
        let e: Vec<String> = exts(&meta).into_iter().collect();
        assert_eq!(e, vec!["htm", "html", "markdown", "rst", "svg"]);
        assert_eq!(ext_of_pattern(&pattern_of_ext("c++")).as_deref(), Some("c++"));
        // the session's default rule is none of Preview's, nor any other's
        assert_eq!(ext_of_pattern(r"(?i)\.(md|markdown|html?|svg)$"), None);
        assert_eq!(ext_of_pattern(r"(?i)\.md$|x$"), None);
        assert_eq!(pattern_of_ext("md"), r"(?i)\.md$");
    }

    #[test]
    fn markdown_is_a_document_only_while_no_setting_names_its_converter() {
        let mut meta = Meta::default();
        assert!(markdown(&meta, "md") && markdown(&meta, "MD") && markdown(&meta, "markdown"));
        assert!(!markdown(&meta, "html") && !markdown(&meta, "svg") && !markdown(&meta, "rst") && !markdown(&meta, ""));
        // the user's own converter: its page, not our drawing
        meta.settings.entry(AttachmentId(7)).or_default().insert("Preview.md".into(), "pandoc -t html5".into());
        assert!(!markdown(&meta, "md"));
        assert!(markdown(&meta, "markdown"), "a setting is one extension's");
        // turned off: no preview at all, and no document
        meta.settings.entry(SERVER).or_default().insert("Preview.md".into(), "".into());
        assert!(!markdown(&meta, "md"));
    }
}
