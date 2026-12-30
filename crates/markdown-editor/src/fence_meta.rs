//! The grammar of a code fence's meta part.
//!
//! A fence's info string is `<lang> <meta>`. The meta part says which snippet
//! the block paints from (`id=`).
//! The document keeps the meta as one opaque string, so a note round-trips
//! whatever it wrote — the tokens this grammar does not interpret stay in the
//! file, untouched.
//!
//! Notes written before the grammar name the snippet with a bare token
//! (`` ```sh 01J8Z6Q3M2X4C9V7B1N0R5T8YD ``), so that spelling stays valid:
//! the first bare token that is not a known flag is the snippet id.

/// One token of a fence's meta part: a `key=value` pair or a bare word.
enum Token<'a> {
    Pair(&'a str, &'a str),
    Bare(&'a str),
}

/// The meta part's tokens, split on whitespace.
///
/// Each token comes with its own text, so a token the grammar does not
/// interpret can be kept verbatim.
fn tokens(meta: &str) -> impl Iterator<Item = (&str, Token<'_>)> {
    meta.split_whitespace().map(|token| {
        let parsed = match token.split_once('=') {
            Some((key, value)) => Token::Pair(key, value),
            None => Token::Bare(token),
        };
        (token, parsed)
    })
}

/// What a meta part says, borrowed from it.
struct RawMeta<'a> {
    id: Option<&'a str>,
    /// The tokens this grammar does not interpret, kept verbatim.
    extra: Vec<&'a str>,
}

/// Read the tokens a meta part holds.
///
/// `id=` carries a value, and any other `key=value` token is left for the host
/// to interpret. A bare token is the legacy snippet id; only the first such
/// token counts, and an explicit `id=` wins over it.
fn scan(meta: &str) -> RawMeta<'_> {
    let mut id = None;
    let mut legacy_id = None;
    let mut extra = Vec::new();
    for (raw, token) in tokens(meta) {
        match token {
            Token::Pair("id", value) if !value.is_empty() && id.is_none() => id = Some(value),
            // A key this grammar does not know, or a second value for a key
            // it already read: the note keeps it, the editor ignores it.
            Token::Pair(..) => extra.push(raw),
            Token::Bare(value) => {
                if legacy_id.is_none() {
                    legacy_id = Some(value);
                } else {
                    extra.push(raw);
                }
            }
        }
    }
    RawMeta {
        id: id.or(legacy_id),
        extra,
    }
}

/// The parsed meta part of a fence's info string.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FenceMeta {
    /// The snippet the block paints from: `id=<id>`, or the legacy bare
    /// token. An explicit `id=` wins over the legacy spelling.
    pub id: Option<String>,
    /// The tokens this grammar does not interpret, kept verbatim so that
    /// writing the meta back does not lose them.
    pub extra: Vec<String>,
}

impl FenceMeta {
    /// Parses the meta part of a fence's info string.
    ///
    /// Tokens are separated by whitespace. `id=` and `out=` carry a value, the
    /// `id=` carries a value, and any other `key=value` token is left for the
    /// host to interpret. A bare token is the legacy snippet id; only the
    /// first such token counts.
    pub fn parse(meta: &str) -> FenceMeta {
        let RawMeta { id, extra } = scan(meta);
        FenceMeta {
            id: id.map(str::to_string),
            extra: extra.into_iter().map(str::to_string).collect(),
        }
    }

    /// The meta part, written back into a fence's meta string.
    ///
    /// The tokens come out in the grammar's order — `id` — followed by the
    /// tokens the file carried that this grammar does not interpret, so a
    /// round trip does not lose them.
    pub fn render(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(3 + self.extra.len());
        if let Some(id) = &self.id {
            parts.push(format!("id={id}"));
        }
        parts.extend(self.extra.iter().cloned());
        parts.join(" ")
    }

    /// Record the snippet the block paints from.
    ///
    /// The token is set, not appended: a meta part that already names a
    /// snippet keeps exactly one `id=`.
    pub fn set_id(&mut self, id: &str) {
        self.id = Some(id.to_string());
    }
}

/// The snippet id a meta part names, borrowed from it.
///
/// The painter resolves a snippet on every frame, so it reads the id without
/// building the whole [`FenceMeta`]. Both go through the same scan, so they
/// always agree.
pub(crate) fn snippet_id(meta: &str) -> Option<&str> {
    scan(meta).id
}
