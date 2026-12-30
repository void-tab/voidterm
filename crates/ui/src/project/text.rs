//! Space text and frontmatter parsing.

use std::{
    fs,
    io::{self, BufRead as _, Read as _},
    path::Path,
};

/// A space file split around the parts the editor owns and the parts it preserves.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct SpaceText {
    /// Leading YAML frontmatter, verbatim, including its closing line.
    pub frontmatter: String,
    /// The first ATX H1's text, when the file has one.
    pub title: Option<String>,
    /// Everything except the frontmatter and the title's H1 line.
    pub body: String,
}

/// Split a space file into frontmatter, its permanent title, and the editable body.
pub(crate) fn split_space_text(text: &str) -> SpaceText {
    let (mut frontmatter, mut rest) = split_leading_frontmatter(text);
    // Keep the blank line Obsidian writes between frontmatter and the title.
    if !frontmatter.is_empty() {
        while let Some(line) = rest.split_inclusive('\n').next() {
            if !line.trim().is_empty() {
                break;
            }
            frontmatter.push_str(line);
            rest = &rest[line.len()..];
        }
    }
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if let Some(title) = line.trim().strip_prefix("# ") {
            let title = title.trim();
            if !title.is_empty() {
                let before = &rest[..offset];
                let before = if before.trim().is_empty() { "" } else { before };
                let body = format!("{}{}", before, &rest[offset + line.len()..]);
                return SpaceText {
                    frontmatter,
                    title: Some(title.to_owned()),
                    body,
                };
            }
        }
        offset += line.len();
    }
    SpaceText {
        frontmatter,
        title: None,
        body: rest.to_owned(),
    }
}

/// Write frontmatter, the permanent H1, and the editor's body back into one file.
pub(crate) fn compose_space_text(frontmatter: &str, title: &str, body: &str) -> String {
    let mut out = String::with_capacity(frontmatter.len() + body.len() + title.len() + 4);
    out.push_str(frontmatter);
    out.push_str("# ");
    out.push_str(title.trim());
    out.push('\n');
    if !body.is_empty() {
        if !body.starts_with('\n') && !body.starts_with("\r\n") {
            out.push('\n');
        }
        out.push_str(body);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// The leading YAML frontmatter, verbatim, and the rest of the document.
fn split_leading_frontmatter(text: &str) -> (String, &str) {
    let Some(first) = text.split_inclusive('\n').next() else {
        return (String::new(), text);
    };
    if first.trim_end_matches(['\r', '\n']) != "---" {
        return (String::new(), text);
    }
    let mut offset = first.len();
    for line in text[offset..].split_inclusive('\n') {
        offset += line.len();
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return (text[..offset].to_owned(), &text[offset..]);
        }
    }
    (String::new(), text)
}

/// How many bytes of a note are read to find its name.
///
/// The name is the heading at the top of the note: a note whose heading is
/// further down is read whole.
const HEAD_BYTES: usize = 4096;

/// The name of the space in the note at `path`: its first heading.
///
/// Only the head of the note is read, because the name sits at the top of it.
/// A note whose heading is not in the head is read whole.
pub(super) fn space_name(path: &Path) -> io::Result<Option<String>> {
    let mut file = fs::File::open(path)?;
    let mut head = [0u8; HEAD_BYTES];
    let read = file.read(&mut head)?;
    let mut head = String::from_utf8_lossy(&head[..read]).into_owned();
    // A head that ends mid-line holds a line that is not whole: the name is
    // not in it, and the note is read whole below.
    if read == HEAD_BYTES && !head.ends_with('\n') {
        match head.rfind('\n') {
            Some(index) => head.truncate(index + 1),
            None => head.clear(),
        }
    }
    if let Some(name) = first_h1(&head) {
        return Ok(Some(name));
    }
    let text = fs::read_to_string(path)?;
    Ok(first_h1(&text))
}

/// The first ATX H1 in a Markdown document, ignoring frontmatter.
pub(crate) fn first_h1(text: &str) -> Option<String> {
    let mut lines = text.lines();
    let mut in_frontmatter = false;
    for (index, line) in lines.by_ref().enumerate() {
        if index == 0 && line.trim() == "---" {
            in_frontmatter = true;
            continue;
        }
        if in_frontmatter {
            if line.trim() == "---" {
                in_frontmatter = false;
            }
            continue;
        }
        if let Some(name) = line.trim().strip_prefix("# ") {
            let name = name.trim();
            if !name.is_empty() {
                return Some(name.to_owned());
            }
        }
    }
    None
}

/// `Privilege Escalation` → `privilege-escalation`.
pub fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in name.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            slug.push(ch);
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    let slug: String = slug.chars().take(64).collect();
    let slug = slug.trim_end_matches('-').to_owned();
    if slug.is_empty() {
        "space".to_owned()
    } else {
        slug
    }
}

/// `privilege-escalation` → `Privilege Escalation`.
pub(super) fn title_case(slug: &str) -> String {
    let mut out = String::with_capacity(slug.len());
    for (index, word) in slug
        .split(['-', '_'])
        .filter(|word| !word.is_empty())
        .enumerate()
    {
        if index > 0 {
            out.push(' ');
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.extend(chars);
        }
    }
    if out.is_empty() { slug.to_owned() } else { out }
}

/// Split leading YAML frontmatter into its raw lines and the body that follows.
fn split_frontmatter(text: &str) -> Option<(Vec<String>, &str)> {
    let first_end = text.find('\n')?;
    if text[..first_end].trim() != "---" {
        return None;
    }
    let mut rest = &text[first_end + 1..];
    let mut block = Vec::new();
    loop {
        let end = rest.find('\n').unwrap_or(rest.len());
        let line = &rest[..end];
        if line.trim() == "---" {
            let body = if end < rest.len() {
                &rest[end + 1..]
            } else {
                ""
            };
            return Some((block, body));
        }
        block.push(line.to_owned());
        if end == rest.len() {
            return None;
        }
        rest = &rest[end + 1..];
    }
}

/// Whether the note's leading YAML frontmatter still carries the legacy `id` or
/// `created` key.
///
/// Reads only the frontmatter block: a note that does not carry these keys is never read
/// in full on project open.
pub(super) fn has_legacy_frontmatter(path: &Path) -> io::Result<bool> {
    let file = fs::File::open(path)?;
    let mut reader = io::BufReader::new(file);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(false);
    }
    if line.trim() != "---" {
        return Ok(false);
    }
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            // An unterminated frontmatter block is not a block to migrate.
            return Ok(false);
        }
        let content = line.trim_end_matches(['\r', '\n']);
        if content.trim() == "---" {
            return Ok(false);
        }
        let key = content
            .split_once(':')
            .map(|(key, _)| key.trim())
            .unwrap_or(content.trim());
        if matches!(key, "id" | "created") {
            return Ok(true);
        }
    }
}

/// Take our `id` out of the frontmatter and drop our `created`; keep everything else.
///
/// Returns the id when one was found and the text that should be on disk. A document with no
/// frontmatter comes back unchanged.
pub(super) fn migrate_frontmatter(text: &str) -> (Option<String>, String) {
    let Some((block, body)) = split_frontmatter(text) else {
        return (None, text.to_owned());
    };
    let mut id = None;
    let mut kept = Vec::new();
    for line in block {
        let key = line
            .split_once(':')
            .map(|(key, _)| key.trim())
            .unwrap_or(line.trim());
        match key {
            "id" => {
                let value = line
                    .split_once(':')
                    .map(|(_, value)| value.trim().trim_matches('"').to_owned())
                    .unwrap_or_default();
                if !value.is_empty() {
                    id = Some(value);
                }
            }
            "created" => {}
            _ => kept.push(line),
        }
    }
    let migrated = if kept.is_empty() {
        body.to_owned()
    } else {
        format!("---\n{}\n---\n{body}", kept.join("\n"))
    };
    (id, migrated)
}
