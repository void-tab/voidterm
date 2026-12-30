//! Fence identifiers for the highlighter.
//!
//! Obsidian highlights fences with Prism, whose language ids and aliases
//! (`shell`, `js`, `ps1`, …) are not the names the bundled syntect syntax set
//! matches: it resolves Sublime grammar names and file extensions. This module
//! spells the ids Obsidian documents the way that set knows them.
//!
//! The document keeps the id the note wrote (`BlockKindData::CodeBlock`), so
//! saving round-trips it; only the renderer's [`gpui::SharedString`] is
//! normalized.

use gpui::SharedString;

/// The highlighter token for an Obsidian fence identifier, or `None` when the
/// fence asks for no highlighting (`text`, `plain`, …).
///
/// Unknown identifiers pass through unchanged: the highlighter still resolves
/// grammar names and file extensions on its own.
/// The language a quickshell block carries: it shows a shell, not code.
pub const QUICKSHELL: &str = "qs";

/// The language a committed session carries: its text is shell output.
pub(crate) const SHELL: &str = "sh";

pub(crate) fn render_token(lang: &str) -> Option<SharedString> {
    let lang = lang.trim();
    if lang.is_empty() {
        return None;
    }
    let token = match lang.to_ascii_lowercase().as_str() {
        // Obsidian's "no language" spellings.
        "text" | "plain" | "plaintext" | "none" => return None,

        // Prism's bash ids and aliases, including shell-session.
        "shell" | "sh" | "bash" | "zsh" | "ksh" | "ash" | "console" | "shell-session"
        | "shellsession" | "sh-session" => "bash",

        // No PowerShell grammar ships with the syntax set. Bash shares its
        // comment, string and `$variable` rules and most control keywords,
        // so it reads closer than any other bundled grammar.
        "powershell" | "ps1" | "pwsh" | "ps" => "bash",

        "fish" => "fish",

        "js" | "javascript" | "node" | "mjs" | "cjs" => "javascript",
        // TSX is the bundled grammar that contains JSX.
        "jsx" => "tsx",
        "ts" | "typescript" => "typescript",
        "coffee" | "coffeescript" => "coffeescript",

        "c" => "c",
        "cpp" | "c++" | "cc" | "cxx" => "cpp",
        "csharp" | "cs" | "c#" | "dotnet" => "cs",
        "objectivec" | "objc" | "objective-c" => "objective-c",
        "fsharp" | "f#" => "f#",
        "java" => "java",
        "kotlin" | "kt" | "kts" => "kotlin",
        "scala" => "scala",
        "swift" => "swift",
        "go" => "go",
        "rust" | "rs" => "rust",
        "dart" => "dart",
        "groovy" => "groovy",
        "zig" => "zig",
        "nix" => "nix",
        "haskell" | "hs" => "haskell",
        "clojure" | "clj" => "clojure",
        "elixir" | "ex" | "exs" => "elixir",
        "erlang" => "erlang",
        "vim" | "viml" => "vim",

        "html" | "htm" => "html",
        "xml" | "svg" | "mathml" | "ssml" | "atom" | "rss" => "xml",
        "css" => "css",
        "scss" => "scss",
        "sass" => "sass",
        "less" => "less",
        "vue" => "vue",
        "svelte" => "svelte",

        "json" | "json5" | "jsonc" | "jsonp" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "ini" | "cfg" => "ini",
        "diff" | "patch" => "diff",
        "http" | "https" => "http",
        "graphql" | "gql" => "graphql",
        "sql" | "mysql" | "postgres" | "postgresql" | "sqlite" | "plsql" => "sql",

        "markdown" | "md" | "mdx" => "markdown",
        "latex" | "tex" => "latex",

        "docker" | "dockerfile" => "dockerfile",
        "make" | "makefile" | "mk" => "makefile",
        "nginx" => "nginx",

        "python" | "py" | "py3" | "pyi" => "python",
        "ruby" | "rb" => "ruby",
        "perl" | "pl" => "perl",
        "php" => "php",
        "lua" => "lua",
        "r" => "r",

        _ => lang,
    };
    Some(token.into())
}

#[cfg(test)]
mod tests {
    use super::render_token;

    /// Every language Obsidian documents, plus the Prism aliases its fences
    /// accept, names a syntax in the highlighter's bundled set. The set is
    /// `two_face::syntax::extra_newlines`, the one the syntect backend parses
    /// with; matching it here catches a table entry the backend would ignore.
    #[test]
    fn every_obsidian_language_resolves() {
        let syntaxes = two_face::syntax::extra_newlines();
        for id in [
            "bash",
            "c",
            "cpp",
            "csharp",
            "css",
            "diff",
            "go",
            "graphql",
            "html",
            "java",
            "javascript",
            "json",
            "kotlin",
            "latex",
            "lua",
            "markdown",
            "objectivec",
            "perl",
            "php",
            "powershell",
            "python",
            "r",
            "ruby",
            "rust",
            "scss",
            "sql",
            "swift",
            "typescript",
            "xml",
            "yaml", // Obsidian's documented ids.
            "shell",
            "sh",
            "zsh",
            "js",
            "ts",
            "jsx",
            "tsx",
            "py",
            "rb",
            "rs",
            "yml",
            "cs",
            "c#",
            "c++",
            "kt",
            "kts",
            "objc",
            "ps1",
            "pwsh",
            "ps",
            "tex",
            "md",
            "mdx",
            "gql",
            "jsonc",
            "json5",
            "htm",
            "svg",
            "toml",
            "ini",
            "dockerfile",
            "docker",
            "makefile",
            "make",
            "nginx",
            "http",
            "https",
            "patch",
            "fish",
            "sass",
            "less",
            "vue",
            "svelte",
            "coffee",
            "coffeescript",
            "dart",
            "groovy",
            "zig",
            "nix",
            "vim",
            "viml",
            "erlang",
            "clojure",
            "clj",
            "elixir",
            "ex",
            "exs",
            "haskell",
            "hs",
            "f#",
            "fsharp",
            "console",
            "shell-session",
            "mysql",
            "postgresql",
            "plsql", // Prism aliases.
        ] {
            let token = render_token(id).unwrap_or_else(|| panic!("{id}: no token"));
            assert!(
                syntaxes.find_syntax_by_token(&token).is_some(),
                "{id} -> {token} is not a syntax in the highlighter's set"
            );
        }
    }

    #[test]
    fn no_language_tokens_are_dropped() {
        for id in ["text", "plain", "plaintext", "none", "", "  "] {
            assert_eq!(render_token(id), None, "{id:?}");
        }
    }

    #[test]
    fn unknown_ids_pass_through_for_token_matching() {
        assert_eq!(
            render_token("sublime-syntax").as_deref(),
            Some("sublime-syntax")
        );
    }
}
