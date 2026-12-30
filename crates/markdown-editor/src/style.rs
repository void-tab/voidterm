use gpui::{Hsla, Pixels};

use gpui_kit::base::SemanticThemeTokens;

/// The colour role an Obsidian callout type is drawn with. The editor's
/// palette has no token for every role, so a host that wants Obsidian's
/// green and amber sets them with [`BlockEditorStyle::with_callout_tone`].
#[non_exhaustive]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CalloutTone {
    /// Quotes and citations.
    Neutral,
    /// Notes, tips, examples: the accent role.
    Info,
    /// Successes.
    Success,
    /// Warnings and questions.
    Warning,
    /// Failures, errors and bugs.
    Danger,
}

impl CalloutTone {
    /// Every role, in the order [`BlockEditorStyle::with_callout_tone`] and
    /// [`BlockEditorStyle::callout_tone`] index them.
    const ALL: [Self; 5] = [
        Self::Neutral,
        Self::Info,
        Self::Success,
        Self::Warning,
        Self::Danger,
    ];

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|tone| *tone == self)
            .unwrap_or_default()
    }
}

/// Presentation seam for [`super::BlockEditor`]. Private fields, `with_*`
/// setters and readers (ARCHITECTURE.md invariant 12). Unset colours are
/// transparent and are filled from the theme tokens by [`Self::resolved`],
/// mirroring `InputEditorStyle::resolved`.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockEditorStyle {
    foreground: Hsla,
    muted_foreground: Hsla,
    caret: Hsla,
    caret_width: Pixels,
    selection: Hsla,
    composition_underline: Hsla,
    /// The accent of each [`CalloutTone`].
    callout: [Hsla; 5],
    wiki_link: Hsla,
    /// The find matches other than the current one.
    find_match: Hsla,
    /// The current find match.
    find_current: Hsla,
}

impl Default for BlockEditorStyle {
    fn default() -> Self {
        let unset = Hsla::transparent_black();
        Self {
            foreground: unset,
            muted_foreground: unset,
            caret: unset,
            caret_width: crate::support::CURSOR_WIDTH,
            selection: unset,
            composition_underline: unset,
            callout: [unset; 5],
            wiki_link: unset,
            find_match: unset,
            find_current: unset,
        }
    }
}

macro_rules! style_field {
    ($with:ident, $get:ident, $ty:ty) => {
        pub fn $with(mut self, value: $ty) -> Self {
            self.$get = value;
            self
        }
        pub fn $get(&self) -> $ty {
            self.$get
        }
    };
}

impl BlockEditorStyle {
    style_field!(with_foreground, foreground, Hsla);
    style_field!(with_muted_foreground, muted_foreground, Hsla);
    style_field!(with_caret, caret, Hsla);
    style_field!(with_caret_width, caret_width, Pixels);
    style_field!(with_selection, selection, Hsla);
    style_field!(with_composition_underline, composition_underline, Hsla);
    style_field!(with_wiki_link, wiki_link, Hsla);
    style_field!(with_find_match, find_match, Hsla);
    style_field!(with_find_current, find_current, Hsla);

    /// Override the accent one [`CalloutTone`] draws its callouts with.
    pub fn with_callout_tone(mut self, tone: CalloutTone, color: Hsla) -> Self {
        self.callout[tone.index()] = color;
        self
    }

    /// The accent a [`CalloutTone`] draws its callouts with; unset tones are
    /// transparent until [`Self::resolved`].
    pub fn callout_tone(&self, tone: CalloutTone) -> Hsla {
        self.callout[tone.index()]
    }

    /// Whether no selection colour was set, so the view uses the text
    /// renderer's own (`TextViewStyle::selection`).
    pub(crate) fn selection_is_default(&self) -> bool {
        self.selection.a == 0.
    }

    /// Fill unset colours from the active palette.
    pub fn resolved(&self, tokens: &SemanticThemeTokens) -> Self {
        let colors = &tokens.colors;
        let or = |value: Hsla, fallback: Hsla| if value.a == 0. { fallback } else { value };
        let foreground = or(self.foreground, colors.foreground);
        let tone = |tone: CalloutTone, fallback: Hsla| or(self.callout[tone.index()], fallback);
        Self {
            foreground,
            muted_foreground: or(self.muted_foreground, colors.muted_foreground),
            caret: or(self.caret, foreground),
            composition_underline: or(self.composition_underline, foreground),
            // The palette has one accent (`primary`), one alarm
            // (`destructive`) and a focus colour (`ring`); a host that wants
            // more sets the tones it cares about.
            callout: [
                tone(CalloutTone::Neutral, colors.muted_foreground),
                tone(CalloutTone::Info, colors.primary),
                tone(CalloutTone::Success, colors.ring),
                tone(CalloutTone::Warning, colors.destructive),
                tone(CalloutTone::Danger, colors.destructive),
            ],
            wiki_link: or(self.wiki_link, colors.ring),
            // A find match is dimmer than the text around it; the current one
            // keeps the text's own colour, so it reads as the one in hand.
            find_match: or(self.find_match, colors.muted_foreground),
            find_current: or(self.find_current, colors.foreground),
            ..self.clone()
        }
    }
}
