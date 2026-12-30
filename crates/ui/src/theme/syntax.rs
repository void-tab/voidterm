//! The syntax-highlight theme for fenced code blocks.
//!
//! The component layer ships its own One Dark/One Light syntax colors, which ignore the
//! window's palette. This module rebuilds that theme from the active palette instead.

use std::sync::Arc;

use gpui_kit::component::highlighter::{
    FontStyle, FontWeightContent, HighlightTheme, SyntaxColors, ThemeStyle,
};
use serde::{Deserialize, Serialize};

use super::palette::{Theme, active, is_light};

/// The palette color a syntax role takes.
#[derive(Clone, Copy)]
enum Tint {
    Blue,
    Teal,
    Green,
    Amber,
    Pink,
    Purple,
    Text,
    Muted,
    Link,
}

impl Tint {
    /// The palette color this tint names.
    fn of(self, palette: &Theme) -> u32 {
        let [blue, teal, green, amber, pink, purple] = palette.swatches;
        match self {
            Self::Blue => blue,
            Self::Teal => teal,
            Self::Green => green,
            Self::Amber => amber,
            Self::Pink => pink,
            Self::Purple => purple,
            Self::Text => palette.doc_text,
            Self::Muted => palette.doc_muted,
            Self::Link => palette.doc_link,
        }
    }
}

/// The syntax roles the palette drives.
///
/// Each role names the upstream field it lives in, so a renamed upstream field breaks the
/// build instead of silently dropping the role's color.
///
/// The upstream spells a role's serde key and its highlighter lookup differently: the
/// doc-comment role is the field `comment_doc`, serialized as `comment_doc`, but looked up
/// as `comment.doc`. The roles below name the fields, because that is what a serialized
/// theme carries, and the two spellings must not be confused: a role written under the
/// lookup name is dropped when the theme is deserialized, leaving that role uncolored.
macro_rules! syntax_roles {
    ($(
        $variant:ident => $field:ident, $tint:expr;
    )*) => {
        /// A syntax role the palette recolors.
        #[derive(Clone, Copy, Debug)]
        enum Role {
            $($variant),*
        }

        impl Role {
            /// Every role, in the upstream's order.
            const ALL: [Self; 41] = [$(Self::$variant),*];

            /// The palette color this role takes.
            fn colour(self, palette: &Theme) -> u32 {
                match self {
                    $(Self::$variant => $tint.of(palette),)*
                }
            }

            /// Repaint this role with `hex`, keeping the upstream theme's font styling.
            fn apply(self, syntax: &mut SyntaxColors, hex: u32) -> Result<(), serde_json::Error> {
                match self {
                    $(
                        Self::$variant => {
                            let base = syntax.$field;
                            syntax.$field = Some(recolor(base, hex)?);
                        }
                    )*
                }
                Ok(())
            }

            /// The upstream style this role carries.
            #[cfg(test)]
            fn style(self, syntax: &SyntaxColors) -> Option<ThemeStyle> {
                match self {
                    $(Self::$variant => syntax.$field,)*
                }
            }
        }
    };
}

syntax_roles! {
    Attribute => attribute, Tint::Amber;
    Boolean => boolean, Tint::Amber;
    Comment => comment, Tint::Muted;
    CommentDoc => comment_doc, Tint::Muted;
    Constant => constant, Tint::Amber;
    Constructor => constructor, Tint::Teal;
    Embedded => embedded, Tint::Text;
    Emphasis => emphasis, Tint::Text;
    EmphasisStrong => emphasis_strong, Tint::Text;
    Enum => enum_, Tint::Teal;
    Function => function, Tint::Blue;
    Hint => hint, Tint::Muted;
    Keyword => keyword, Tint::Purple;
    Label => label, Tint::Text;
    LinkText => link_text, Tint::Blue;
    LinkUri => link_uri, Tint::Link;
    Number => number, Tint::Amber;
    Operator => operator, Tint::Text;
    Predictive => predictive, Tint::Muted;
    Preproc => preproc, Tint::Purple;
    Primary => primary, Tint::Text;
    Property => property, Tint::Pink;
    Punctuation => punctuation, Tint::Text;
    PunctuationBracket => punctuation_bracket, Tint::Text;
    PunctuationDelimiter => punctuation_delimiter, Tint::Text;
    PunctuationListMarker => punctuation_list_marker, Tint::Muted;
    PunctuationSpecial => punctuation_special, Tint::Purple;
    String => string, Tint::Green;
    StringEscape => string_escape, Tint::Amber;
    StringRegex => string_regex, Tint::Green;
    StringSpecial => string_special, Tint::Pink;
    StringSpecialSymbol => string_special_symbol, Tint::Pink;
    Tag => tag, Tint::Pink;
    TagDoctype => tag_doctype, Tint::Muted;
    TextCodeSpan => text_code_span, Tint::Text;
    TextLiteral => text_literal, Tint::Text;
    Title => title, Tint::Blue;
    Type => type_, Tint::Teal;
    Variable => variable, Tint::Text;
    VariableSpecial => variable_special, Tint::Pink;
    Variant => variant, Tint::Teal;
}

/// The upstream's role style, mirrored.
///
/// The upstream keeps a role's style in a type with private fields, so the style is read and
/// written through this shape: the font styling is carried over as it is, and only the color
/// is replaced.
#[derive(Debug, Default, Serialize, Deserialize)]
struct StyleSpec {
    color: Option<String>,
    font_style: Option<FontStyle>,
    font_weight: Option<FontWeightContent>,
}

/// Repaint a role with `hex`, keeping the upstream theme's font styling.
fn recolor(base: Option<ThemeStyle>, hex: u32) -> Result<ThemeStyle, serde_json::Error> {
    let mut spec = match base {
        Some(style) => serde_json::from_value::<StyleSpec>(serde_json::to_value(style)?)?,
        None => StyleSpec::default(),
    };
    spec.color = Some(format!("#{hex:06x}"));
    serde_json::from_value::<ThemeStyle>(serde_json::to_value(spec)?)
}

/// The code-block highlighter palette for the active theme.
///
/// The component layer ships One Dark/One Light syntax colors, which ignore the window's
/// palette. This keeps the default theme's font weights and italics, then replaces every
/// syntax color with a role from the active palette: comments and punctuation take the
/// document's muted/text colors, and keywords, strings, numbers, functions, types, and tags
/// take the same six swatches the sidebar uses for spaces. Switching presets or overrides
/// recolors every fence with the rest of the window.
pub(crate) fn highlight_theme() -> Arc<HighlightTheme> {
    let palette = active();
    let base = if is_light() {
        HighlightTheme::default_light()
    } else {
        HighlightTheme::default_dark()
    };
    let mut theme = (*base).clone();
    theme.name = "voidterm".to_owned();
    for role in Role::ALL {
        if let Err(error) = role.apply(&mut theme.style.syntax, role.colour(&palette)) {
            tracing::warn!("theme: could not build the syntax theme ({error})");
            return base;
        }
    }
    Arc::new(theme)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::activate;
    use crate::theme::color;
    use crate::theme::presets::ThemePreset;
    use gpui_kit::HighlightStyle;

    /// The theme the YAML round trip produced, kept as the reference the direct build is
    /// checked against.
    ///
    /// The role keys are the upstream's serde keys, not the names the highlighter looks
    /// roles up by: the doc-comment role is `comment_doc`, not `comment.doc`.
    fn yaml_highlight_theme() -> Arc<HighlightTheme> {
        let palette = active();
        let base = if is_light() {
            HighlightTheme::default_light()
        } else {
            HighlightTheme::default_dark()
        };
        let mut theme = serde_yaml::to_value(base.as_ref()).expect("serialized theme");
        theme["name"] = serde_yaml::Value::String("voidterm".to_owned());

        let [blue, teal, green, amber, pink, purple] = palette.swatches;
        let (text, muted, link) = (palette.doc_text, palette.doc_muted, palette.doc_link);
        let roles = [
            ("attribute", amber),
            ("boolean", amber),
            ("comment", muted),
            ("comment_doc", muted),
            ("constant", amber),
            ("constructor", teal),
            ("embedded", text),
            ("emphasis", text),
            ("emphasis.strong", text),
            ("enum", teal),
            ("function", blue),
            ("hint", muted),
            ("keyword", purple),
            ("label", text),
            ("link_text", blue),
            ("link_uri", link),
            ("number", amber),
            ("operator", text),
            ("predictive", muted),
            ("preproc", purple),
            ("primary", text),
            ("property", pink),
            ("punctuation", text),
            ("punctuation.bracket", text),
            ("punctuation.delimiter", text),
            ("punctuation.list_marker", muted),
            ("punctuation.special", purple),
            ("string", green),
            ("string.escape", amber),
            ("string.regex", green),
            ("string.special", pink),
            ("string.special.symbol", pink),
            ("tag", pink),
            ("tag.doctype", muted),
            ("text.code.span", text),
            ("text.literal", text),
            ("title", blue),
            ("type", teal),
            ("variable", text),
            ("variable.special", pink),
            ("variant", teal),
        ];
        let syntax = &mut theme["style"]["syntax"];
        for (role, hex) in roles {
            set_syntax_color(syntax, role, hex);
        }

        Arc::new(serde_yaml::from_value::<HighlightTheme>(theme).expect("syntax theme"))
    }

    /// Set a syntax role's foreground, keeping the default theme's weight and italics.
    fn set_syntax_color(syntax: &mut serde_yaml::Value, role: &str, hex: u32) {
        let color = serde_yaml::Value::String(format!("#{hex:06x}"));
        let Some(map) = syntax.as_mapping_mut() else {
            return;
        };
        match map.get_mut(role) {
            Some(serde_yaml::Value::Mapping(style)) => {
                style.insert("color".into(), color);
            }
            _ => {
                let mut style = serde_yaml::Mapping::new();
                style.insert("color".into(), color);
                map.insert(role.into(), serde_yaml::Value::Mapping(style));
            }
        }
    }

    #[test]
    fn the_direct_build_matches_the_yaml_round_trip() {
        for preset in ThemePreset::ALL {
            activate(Theme::preset(preset));
            assert_eq!(
                *highlight_theme(),
                *yaml_highlight_theme(),
                "{} builds a different syntax theme",
                preset.slug()
            );
        }
    }

    /// The style a role carries in the built theme.
    fn role_style(role: Role, syntax: &SyntaxColors) -> Option<HighlightStyle> {
        let style = role.style(syntax)?;
        Some(style.into())
    }

    #[test]
    fn every_palette_driven_role_carries_the_palette_colour() {
        use gpui_kit::Hsla;

        for preset in ThemePreset::ALL {
            activate(Theme::preset(preset));
            let palette = active();
            let theme = highlight_theme();
            for role in Role::ALL {
                let Some(style) = role_style(role, &theme.style.syntax) else {
                    panic!("{} leaves the {role:?} role unstyled", preset.slug());
                };
                let Some(colour) = style.color else {
                    panic!("{} leaves the {role:?} role uncolored", preset.slug());
                };
                assert_eq!(
                    colour,
                    Hsla::from(color(role.colour(&palette))),
                    "{} paints the {role:?} role with the wrong color",
                    preset.slug(),
                );
            }
        }
    }

    #[test]
    fn syntax_colors_follow_the_active_palette() {
        use gpui_kit::Hsla;
        use gpui_kit::base::input::HighlightStyleResolver as _;

        let role = |name: &str| {
            let style = HighlightTheme::style(&highlight_theme(), name).expect(name);
            style.color.expect("a syntax color")
        };

        activate(Theme::preset(ThemePreset::Nord));
        let nord = Theme::preset(ThemePreset::Nord);
        assert_eq!(role("keyword"), Hsla::from(color(nord.swatches[5])));
        assert_eq!(role("string"), Hsla::from(color(nord.swatches[2])));
        assert_eq!(role("function"), Hsla::from(color(nord.swatches[0])));
        assert_eq!(role("comment"), Hsla::from(color(nord.doc_muted)));
        assert_eq!(
            role("punctuation.list_marker"),
            Hsla::from(color(nord.doc_muted))
        );

        activate(Theme::preset(ThemePreset::Light));
        let light = Theme::preset(ThemePreset::Light);
        assert_eq!(role("keyword"), Hsla::from(color(light.swatches[5])));
        assert_ne!(
            role("keyword"),
            Hsla::from(color(nord.swatches[5])),
            "a preset switch recolors the fences"
        );
    }
}
