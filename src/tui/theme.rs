use ratatui::style::Color;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Theme {
    Classic,
    #[default]
    #[serde(other)]
    Gruvbox,
}

impl Theme {
    pub fn name(self) -> &'static str {
        match self {
            Self::Gruvbox => "Gruvbox",
            Self::Classic => "Classic",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Gruvbox => Self::Classic,
            Self::Classic => Self::Gruvbox,
        }
    }

    pub fn palette(self) -> &'static Palette {
        match self {
            Self::Gruvbox => &GRUVBOX,
            Self::Classic => &CLASSIC,
        }
    }
}

pub(super) struct Palette {
    pub background: Color,
    pub panel: Color,
    pub player: Color,
    pub border: Color,
    pub strong_border: Color,
    pub foreground: Color,
    pub muted: Color,
    pub accent: Color,
    pub secondary: Color,
    pub error: Color,
    pub selected: Color,
    pub meter: [Color; 4],
}

const GRUVBOX: Palette = Palette {
    background: Color::Rgb(40, 40, 40),
    panel: Color::Rgb(50, 48, 47),
    player: Color::Rgb(60, 56, 54),
    border: Color::Rgb(80, 73, 69),
    strong_border: Color::Rgb(124, 111, 100),
    foreground: Color::Rgb(235, 219, 178),
    muted: Color::Rgb(189, 174, 147),
    accent: Color::Rgb(250, 189, 47),
    secondary: Color::Rgb(142, 192, 124),
    error: Color::Rgb(251, 73, 52),
    selected: Color::Rgb(80, 73, 69),
    meter: [
        Color::Rgb(254, 128, 25),
        Color::Rgb(250, 189, 47),
        Color::Rgb(184, 187, 38),
        Color::Rgb(142, 192, 124),
    ],
};

const CLASSIC: Palette = Palette {
    background: Color::Rgb(12, 15, 23),
    panel: Color::Rgb(17, 22, 32),
    player: Color::Rgb(20, 29, 42),
    border: Color::Rgb(40, 49, 65),
    strong_border: Color::Rgb(67, 87, 108),
    foreground: Color::Rgb(226, 232, 242),
    muted: Color::Rgb(121, 136, 158),
    accent: Color::Rgb(130, 231, 186),
    secondary: Color::Rgb(190, 169, 250),
    error: Color::Rgb(246, 139, 151),
    selected: Color::Rgb(27, 51, 47),
    meter: [
        Color::Rgb(190, 169, 250),
        Color::Rgb(141, 183, 250),
        Color::Rgb(118, 209, 224),
        Color::Rgb(130, 231, 186),
    ],
};
