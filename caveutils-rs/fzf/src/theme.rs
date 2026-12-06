//! Colours and attributes: the schemes of fzf and the `--color` option. Ported from `fzf/theme.c`.

use std::process::{Command, Stdio};

/// -1 the colour of the terminal, -2 not set, 0 to 255 the palette, `RGB | 0xrrggbb` a true colour.
pub type Colour = i32;
pub const DEFAULT: Colour = -1;
pub const UNSET: Colour = -2;
pub const RGB: Colour = 0x100_0000;

pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const ITALIC: u8 = 4;
pub const UNDERLINE: u8 = 8;
pub const BLINK: u8 = 16;
pub const REVERSE: u8 = 32;
pub const STRIKE: u8 = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Style {
    pub fg: Colour,
    pub bg: Colour,
    pub attr: u8,
}

impl Style {
    pub const PLAIN: Style = Style { fg: DEFAULT, bg: DEFAULT, attr: 0 };

    pub const fn new(fg: Colour, bg: Colour, attr: u8) -> Style {
        Style { fg, bg, attr }
    }

    /// `over` on top of this: the colours it names and the attributes of both.
    pub fn under(self, over: Style) -> Style {
        Style {
            fg: if over.fg >= 0 { over.fg } else { self.fg },
            bg: if over.bg >= 0 { over.bg } else { self.bg },
            attr: self.attr | over.attr,
        }
    }

    pub fn on(self, bg: Colour) -> Style {
        Style { bg, ..self }
    }

    /// The escape sequence that sets exactly this style.
    pub fn sgr(self, out: &mut Vec<u8>) {
        use std::io::Write;
        out.extend_from_slice(b"\x1b[0");
        for (bit, code) in [(BOLD, 1), (DIM, 2), (ITALIC, 3), (UNDERLINE, 4), (BLINK, 5), (REVERSE, 7), (STRIKE, 9)] {
            if self.attr & bit != 0 {
                let _ = write!(out, ";{code}");
            }
        }
        for (colour, base) in [(self.fg, 30), (self.bg, 40)] {
            let _ = match colour {
                c if c < 0 => Ok(()),
                c if c & RGB != 0 => write!(out, ";{};2;{};{};{}", base + 8, (c >> 16) & 255, (c >> 8) & 255, c & 255),
                c @ 0..8 => write!(out, ";{}", base + c),
                c @ 8..16 => write!(out, ";{}", base + 60 + c - 8),
                c => write!(out, ";{};5;{c}", base + 8),
            };
        }
        out.push(b'm');
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// The list; its background is that of everything.
    Normal,
    Match,
    /// The line under the cursor.
    Current,
    CurrentMatch,
    Info,
    Border,
    Prompt,
    Pointer,
    Marker,
    Spinner,
    Header,
    Footer,
    Query,
    Gutter,
    Disabled,
    Separator,
    Scrollbar,
    Ghost,
    Selected,
    /// The output of the preview, its frame and its scrollbar.
    Preview,
    PreviewBorder,
    PreviewScrollbar,
    /// The label of `--border` and the labels of the parts, each with the border of its part.
    Label,
    ListBorder,
    ListLabel,
    InputBorder,
    InputLabel,
    HeaderBorder,
    HeaderLabel,
    FooterBorder,
    FooterLabel,
    PreviewLabel,
    /// Accepted in `--color` for the parts that are not ported.
    Other,
}

const SLOTS: usize = Slot::Other as usize + 1;

#[derive(Clone)]
pub struct Theme {
    slots: [Style; SLOTS],
    coloured: bool,
}

impl std::ops::Index<Slot> for Theme {
    type Output = Style;
    fn index(&self, slot: Slot) -> &Style {
        &self.slots[slot as usize]
    }
}

fn scheme(colours: &[(Slot, Colour, Colour, u8)]) -> Theme {
    let mut theme = Theme { slots: [Style::new(UNSET, UNSET, 0); SLOTS], coloured: true };
    theme.slots[Slot::Normal as usize] = Style::new(DEFAULT, UNSET, 0);
    theme.slots[Slot::Ghost as usize] = Style::new(DEFAULT, UNSET, DIM);
    for &(slot, fg, bg, attr) in colours {
        theme.slots[slot as usize] = Style::new(fg, bg, attr);
    }
    theme
}

impl Theme {
    /// What is used when nothing else is said: the dark scheme where the terminal has more than 16 colours, found out
    /// as the original does, from the name in `$TERM` and else from `tput colors`.
    pub fn of_terminal() -> Theme {
        let named = std::env::var_os("TERM").is_some_and(|t| t.to_string_lossy().contains("256"));
        let many = named || {
            let asked = Command::new("tput").arg("colors").stderr(Stdio::null()).output();
            asked.is_ok_and(|a| String::from_utf8_lossy(&a.stdout).trim().parse::<u32>().is_ok_and(|n| n > 16))
        };
        if many { Theme::dark() } else { Theme::sixteen() }
    }

    pub fn dark() -> Theme {
        use Slot::*;
        scheme(&[
            (Match, 108, UNSET, 0),
            (Current, 254, 236, BOLD),
            (CurrentMatch, 151, UNSET, 0),
            (Info, 144, UNSET, 0),
            (Border, 59, UNSET, 0),
            (Label, 145, UNSET, 0),
            (Prompt, 110, UNSET, BOLD),
            (Pointer, 161, UNSET, BOLD),
            (Marker, 168, UNSET, 0),
            (Spinner, 148, UNSET, 0),
            (Header, 109, UNSET, 0),
            (Footer, 109, UNSET, 0),
            (Query, DEFAULT, UNSET, BOLD),
        ])
    }

    fn light() -> Theme {
        use Slot::*;
        scheme(&[
            (Match, 66, UNSET, 0),
            (Current, 237, 251, BOLD),
            (CurrentMatch, 23, UNSET, 0),
            (Info, 101, UNSET, 0),
            (Border, 145, UNSET, 0),
            (Label, 59, UNSET, 0),
            (Prompt, 25, UNSET, BOLD),
            (Pointer, 161, UNSET, BOLD),
            (Marker, 168, UNSET, 0),
            (Spinner, 65, UNSET, 0),
            (Header, 31, UNSET, 0),
            (Footer, 31, UNSET, 0),
            (Query, DEFAULT, UNSET, BOLD),
        ])
    }

    fn sixteen() -> Theme {
        use Slot::*;
        scheme(&[
            (Match, 2, UNSET, 0),
            (Current, 15, 8, BOLD),
            (CurrentMatch, 10, UNSET, 0),
            (Info, 3, UNSET, 0),
            (Prompt, 4, UNSET, BOLD),
            (Pointer, 1, UNSET, BOLD),
            (Marker, 5, UNSET, 0),
            (Spinner, 2, UNSET, 0),
            (Header, 6, UNSET, 0),
            (Footer, 6, UNSET, 0),
            (Query, DEFAULT, UNSET, BOLD),
            (Border, DEFAULT, UNSET, DIM),
            (Label, DEFAULT, UNSET, 0),
            (Separator, DEFAULT, UNSET, DIM),
            (Scrollbar, DEFAULT, UNSET, DIM),
        ])
    }

    /// The TempleOS-like scheme (blue ground, yellow text) of the C version.
    fn temple() -> Theme {
        use Slot::*;
        scheme(&[
            (Normal, 11, 4, 0),
            (Current, 0, 14, BOLD),
            (Match, 15, UNSET, BOLD),
            (CurrentMatch, 4, UNSET, BOLD),
            (Info, 14, UNSET, 0),
            (Border, 14, UNSET, 0),
            (Label, DEFAULT, UNSET, 0),
            (Prompt, 15, UNSET, BOLD),
            (Pointer, 12, UNSET, BOLD),
            (Marker, 10, UNSET, 0),
            (Header, 14, UNSET, 0),
            (Footer, 14, UNSET, 0),
            (Gutter, 4, UNSET, 0),
            (Query, 15, UNSET, BOLD),
        ])
    }

    /// No colours, only attributes.
    pub fn plain() -> Theme {
        use Slot::*;
        let mut theme = scheme(&[
            (Current, DEFAULT, DEFAULT, BOLD | REVERSE),
            (CurrentMatch, DEFAULT, DEFAULT, BOLD | REVERSE | UNDERLINE),
            (Prompt, DEFAULT, DEFAULT, BOLD),
            (Pointer, DEFAULT, DEFAULT, BOLD),
            (Query, DEFAULT, DEFAULT, BOLD),
            (Border, DEFAULT, DEFAULT, DIM),
            (Label, DEFAULT, DEFAULT, 0),
            (Gutter, DEFAULT, DEFAULT, DIM),
            (Separator, DEFAULT, DEFAULT, DIM),
            (Scrollbar, DEFAULT, DEFAULT, DIM),
            (Ghost, DEFAULT, DEFAULT, DIM),
        ]);
        theme.coloured = false;
        theme
    }

    /// Applies one `--color` value: schemes and `name:colour:attribute...`, separated by commas.
    pub fn apply(&mut self, spec: &str) -> Result<(), String> {
        for item in spec.split([',', '\n']).map(str::trim).filter(|s| !s.is_empty()) {
            match item {
                "dark" => *self = Theme::dark(),
                "light" => *self = Theme::light(),
                "16" | "base16" => *self = Theme::sixteen(),
                "temple" => *self = Theme::temple(),
                "bw" | "no" => *self = Theme::plain(),
                _ => self.set(item)?,
            }
        }
        Ok(())
    }

    fn set(&mut self, item: &str) -> Result<(), String> {
        use Slot::*;
        let invalid = || format!("invalid color specification: {item}");
        let mut parts = item.split(':');
        let (slot, background) = match parts.next().ok_or_else(invalid)? {
            "fg" | "list-fg" => (Normal, false),
            "bg" | "list-bg" => (Normal, true),
            "hl" => (Match, false),
            "fg+" => (Current, false),
            "bg+" => (Current, true),
            "hl+" => (CurrentMatch, false),
            "info" => (Info, false),
            "border" => (Border, false),
            "list-border" => (ListBorder, false),
            "input-border" => (InputBorder, false),
            "header-border" => (HeaderBorder, false),
            "footer-border" => (FooterBorder, false),
            "prompt" => (Prompt, false),
            "pointer" => (Pointer, false),
            "marker" => (Marker, false),
            "spinner" => (Spinner, false),
            "header" | "header-fg" => (Header, false),
            "header-bg" => (Header, true),
            "footer" | "footer-fg" => (Footer, false),
            "footer-bg" => (Footer, true),
            "query" | "input-fg" => (Query, false),
            "input-bg" => (Query, true),
            "gutter" => (Gutter, false),
            "disabled" => (Disabled, false),
            "separator" => (Separator, false),
            "scrollbar" => (Scrollbar, false),
            "ghost" => (Ghost, false),
            "selected-fg" => (Selected, false),
            "selected-bg" => (Selected, true),
            "preview-fg" => (Preview, false),
            "preview-bg" => (Preview, true),
            "preview-border" => (PreviewBorder, false),
            "preview-scrollbar" => (PreviewScrollbar, false),
            "label" | "border-label" => (Label, false),
            "list-label" => (ListLabel, false),
            "input-label" => (InputLabel, false),
            "header-label" => (HeaderLabel, false),
            "footer-label" => (FooterLabel, false),
            "preview-label" => (PreviewLabel, false),
            "nth" => (Other, false),
            _ => return Err(invalid()),
        };
        // attributes add to those the slot has from the start, unless `regular` takes those away
        let (mut colour, mut attr, mut regular) = (UNSET, 0, false);
        for part in parts.filter(|p| !p.is_empty()) {
            if let Some(bit) = attribute(part) {
                if bit == 0 {
                    (attr, regular) = (0, true);
                }
                attr |= bit;
            } else {
                colour = parse_colour(part).ok_or_else(invalid)?;
            }
        }
        let style = &mut self.slots[slot as usize];
        if background {
            if colour != UNSET {
                style.bg = colour;
            }
        } else {
            if colour != UNSET {
                style.fg = colour;
            }
            if regular {
                style.attr = attr;
            } else {
                style.attr |= attr;
            }
        }
        Ok(())
    }

    /// False with `--no-color`: only attributes are left.
    pub fn coloured(&self) -> bool {
        self.coloured
    }

    /// `--no-bold`.
    pub fn without_bold(&mut self) {
        self.slots.iter_mut().for_each(|s| s.attr &= !BOLD);
    }

    /// Fills in the colours that follow from others.
    pub fn resolve(mut self) -> Theme {
        use Slot::*;
        if self.coloured {
            let current = self[Current].bg;
            let current = if current == UNSET { 236 } else { current };
            self.slots[Current as usize].bg = current;
            if self[Gutter].fg == UNSET {
                self.slots[Gutter as usize].fg = current;
            }
            for slot in [Pointer, Marker] {
                if self[slot].bg == UNSET {
                    self.slots[slot as usize].bg = current;
                }
            }
        }
        // a scrollbar colour that was asked for goes for the preview too, unless its frame has a colour of its own
        let scrollbar = if self[PreviewBorder].fg == UNSET && self[Scrollbar].fg != UNSET { Scrollbar } else { PreviewBorder };
        for (slot, from) in [(Separator, Border), (Scrollbar, Border)] {
            let from = self[from];
            let style = &mut self.slots[slot as usize];
            if style.fg == UNSET {
                style.fg = from.fg;
            }
        }
        // what is typed while it does not search looks like what searches, as far as nothing else is asked for
        let query = self[Query];
        let disabled = &mut self.slots[Disabled as usize];
        if disabled.fg == UNSET {
            disabled.fg = query.fg;
        }
        if disabled.bg == UNSET {
            disabled.bg = query.bg;
        }
        if disabled.attr == 0 {
            disabled.attr = query.attr;
        }
        // the preview takes after the list, its frame after the borders
        for (slot, from) in [(Preview, Normal), (PreviewBorder, Border), (PreviewScrollbar, scrollbar)] {
            let from = self[from];
            let style = &mut self.slots[slot as usize];
            if style.fg == UNSET {
                style.fg = from.fg;
                style.attr |= from.attr;
            }
            if style.bg == UNSET && slot == Preview {
                style.bg = from.bg;
            }
        }
        // the borders of the parts take after the border of the finder, the labels after the label
        for (slot, from) in [
            (ListBorder, Border), (InputBorder, Border), (HeaderBorder, Border), (FooterBorder, Border), (Label, Border),
            (ListLabel, Label), (InputLabel, Label), (HeaderLabel, Label), (FooterLabel, Label), (PreviewLabel, Label),
        ] {
            let from = self[from];
            let style = &mut self.slots[slot as usize];
            if style.fg == UNSET {
                style.fg = from.fg;
                style.attr |= from.attr;
            }
        }
        for style in &mut self.slots {
            if style.fg == UNSET {
                style.fg = DEFAULT;
            }
            if style.bg == UNSET {
                style.bg = DEFAULT;
            }
        }
        self
    }
}

fn attribute(name: &str) -> Option<u8> {
    Some(match name {
        "regular" | "normal" => 0,
        "bold" => BOLD,
        "dim" => DIM,
        "italic" => ITALIC,
        "underline" => UNDERLINE,
        "blink" => BLINK,
        "reverse" => REVERSE,
        "strikethrough" => STRIKE,
        _ => return None,
    })
}

fn parse_colour(name: &str) -> Option<Colour> {
    const NAMES: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
    if name == "-1" || name == "default" {
        return Some(DEFAULT);
    }
    if name == "grey" || name == "gray" {
        return Some(8);
    }
    let (bright, plain) = match name.strip_prefix("bright-") {
        Some(rest) => (8, rest),
        None => (0, name),
    };
    if let Some(n) = NAMES.iter().position(|&n| n == plain) {
        return Some(n as Colour + bright);
    }
    if let Some(hex) = name.strip_prefix('#') {
        let valid = hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit());
        return valid.then(|| i32::from_str_radix(hex, 16).ok().map(|v| RGB | v)).flatten();
    }
    name.parse::<u8>().ok().map(Colour::from)
}

/// One theme file for every tool, as in the C version: `$FZF_THEME_FILE`, else `~/.config/fzf/theme`. It holds a
/// `--color` value; lines starting with `#` are comments.
pub fn from_file() -> Option<String> {
    let named = std::env::var_os("FZF_THEME_FILE").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    let path = named.or_else(|| {
        let config = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
        config.or_else(|| Some(std::path::PathBuf::from(std::env::var_os("HOME")?).join(".config"))).map(|c| c.join("fzf/theme"))
    })?;
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect::<Vec<_>>().join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_specifications() {
        let mut theme = Theme::dark();
        theme.apply("hl:red:underline,bg+:#102030,info:italic,fg+:bright-white").unwrap();
        let theme = theme.resolve();
        assert_eq!(theme[Slot::Match], Style::new(1, DEFAULT, UNDERLINE));
        assert_eq!(theme[Slot::Current], Style::new(15, RGB | 0x102030, BOLD));
        assert_eq!(theme[Slot::Info], Style::new(144, DEFAULT, ITALIC));
        assert_eq!(theme[Slot::Gutter].fg, RGB | 0x102030);
        let mut theme = Theme::dark();
        theme.apply("info:italic:3").unwrap();
        assert_eq!(theme.resolve()[Slot::Info], Style::new(3, DEFAULT, ITALIC));
        assert!(Theme::dark().apply("nonsense:1").is_err());
        assert!(Theme::dark().apply("fg:300").is_err());
    }
}
