//! Key bindings: the names of keys and events, the actions, the syntax of `--bind` and the keys that are bound from the
//! start. Ported from `options.go` and `terminal.go` of fzf 0.75.0.

use std::collections::HashMap;

use crate::keys::{ALT, CTRL, Code, Key, SHIFT};
use crate::window::PreviewWindow;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Event {
    Start,
    Load,
    Change,
    Focus,
    Result,
    ResultFinal,
    One,
    Zero,
    Multi,
    BackwardEof,
    Resize,
    Jump,
    JumpCancel,
    ClickHeader,
    ClickFooter,
    /// With the interval in milliseconds.
    Every(u32),
}

/// What an action can be bound to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Trigger {
    Key(Key),
    Event(Event),
}

macro_rules! kinds {
    ($($kind:ident)*) => {
        /// What an action does; the names are those of the original, from which `$FZF_ACTION` is made.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Kind {
            $($kind,)*
        }
    };
}

kinds! {
    Ignore Click Char BeginningOfLine Abort Accept AcceptNonEmpty AcceptOrPrintQuery BackwardChar BackwardDeleteChar
    BackwardDeleteCharEof BackwardWord BackwardSubWord Cancel ChangeBorderLabel ChangeGhost ChangeHeader ChangeHeaderLines
    ChangeFooter ChangeHeaderLabel ChangeFooterLabel ChangeInfoCommand ChangeInputLabel ChangeListLabel ChangeMulti
    ChangeNth ChangeWithNth ChangePointer ChangePreview ChangePreviewLabel ChangePreviewWindow ChangePrompt ChangeQuery
    ClearScreen ClearQuery ClearSelection Close DeleteChar DeleteCharEof EndOfLine ForwardChar ForwardWord ForwardSubWord
    KillLine KillWord KillSubWord UnixLineDiscard UnixWordRubout Yank BackwardKillWord BackwardKillSubWord SelectAll
    DeselectAll Toggle ToggleSearch ToggleAll ToggleDown ToggleUp ToggleIn ToggleOut ToggleTrack ToggleTrackCurrent
    ToggleHeader ToggleWrap ToggleWrapWord ToggleMultiLine ToggleHscroll ToggleRaw EnableRaw DisableRaw TrackCurrent
    ToggleInput HideInput ShowInput UntrackCurrent Down DownMatch Up UpMatch PageUp PageDown Position HalfPageUp
    HalfPageDown OffsetUp OffsetDown OffsetMiddle Jump JumpAccept PrintQuery RefreshPreview ReplaceQuery ToggleSort
    ShowPreview HidePreview TogglePreview TogglePreviewWrap TogglePreviewWrapWord Transform TransformBorderLabel
    TransformGhost TransformHeader TransformHeaderLines TransformFooter TransformHeaderLabel TransformFooterLabel
    TransformInfoCommand TransformInputLabel TransformListLabel TransformNth TransformWithNth TransformPointer
    TransformPreviewLabel TransformPrompt TransformQuery TransformSearch Trigger BgTransform BgTransformBorderLabel
    BgTransformGhost BgTransformHeader BgTransformHeaderLines BgTransformFooter BgTransformHeaderLabel
    BgTransformFooterLabel BgTransformInfoCommand BgTransformInputLabel BgTransformListLabel BgTransformNth
    BgTransformWithNth BgTransformPointer BgTransformPreviewLabel BgTransformPrompt BgTransformQuery BgTransformSearch
    BgCancel Search Preview PreviewTop PreviewBottom PreviewUp PreviewDown PreviewPageUp PreviewPageDown
    PreviewHalfPageUp PreviewHalfPageDown PrevHistory PrevSelected Print Put NextHistory NextSelected Execute
    ExecuteSilent ExecuteMulti SigStop Best First Last Reload ReloadSync DisableSearch EnableSearch Select Deselect
    Unbind Rebind ToggleBind Become ShowHeader HideHeader Bell Exclude ExcludeMulti Wait
}

impl Kind {
    /// The name as `$FZF_ACTION` gives it.
    pub fn name(self) -> String {
        let mut name = String::new();
        for c in format!("{self:?}").chars() {
            if c.is_ascii_uppercase() && !name.is_empty() {
                name.push('-');
            }
            name.push(c.to_ascii_lowercase());
        }
        name
    }

    /// Whether this needs a part of fzf that is not there yet.
    pub fn unported(self) -> bool {
        use Kind::*;
        matches!(
            self,
            ChangeBorderLabel | ChangeHeaderLines | ChangeHeaderLabel | ChangeFooterLabel | ChangeInfoCommand | ChangeInputLabel
                | ChangeListLabel | ChangeNth | ChangeWithNth | ChangePreviewLabel | ToggleTrack | ToggleTrackCurrent | ToggleWrap
                | ToggleWrapWord | ToggleMultiLine | ToggleRaw | EnableRaw | DisableRaw | TrackCurrent | UntrackCurrent | Jump
                | JumpAccept | TransformBorderLabel | TransformHeaderLines | TransformHeaderLabel | TransformFooterLabel
                | TransformInfoCommand | TransformInputLabel | TransformListLabel | TransformNth | TransformWithNth
                | TransformPreviewLabel | BgTransform | BgTransformBorderLabel | BgTransformGhost | BgTransformHeader
                | BgTransformHeaderLines | BgTransformFooter | BgTransformHeaderLabel | BgTransformFooterLabel
                | BgTransformInfoCommand | BgTransformInputLabel | BgTransformListLabel | BgTransformNth | BgTransformWithNth
                | BgTransformPointer | BgTransformPreviewLabel | BgTransformPrompt | BgTransformQuery | BgTransformSearch | BgCancel
                | PrevHistory | NextHistory | SigStop
        )
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Action {
    pub kind: Kind,
    pub arg: String,
}

impl Action {
    pub fn new(kind: Kind) -> Action {
        Action { kind, arg: String::new() }
    }
}

pub type Keymap = HashMap<Trigger, Vec<Action>>;

/* ------------------------------------------------------------------------------------------------------------ keys */

/// The keys that are named with the modifiers in front, and the modifiers they come with.
const NAMED: &[(&str, Code)] = &[
    ("up", Code::Up), ("down", Code::Down), ("left", Code::Left), ("right", Code::Right), ("home", Code::Home),
    ("end", Code::End), ("delete", Code::Delete), ("page-up", Code::PageUp), ("page-down", Code::PageDown),
];

fn key(code: Code, mods: u8) -> Trigger {
    Trigger::Key(Key { code, mods })
}

/// A key or an event by one of the names that stand for just that.
fn fixed(name: &str) -> Option<Trigger> {
    use Code::*;
    use Event as E;
    let event = |e| Some(Trigger::Event(e));
    let k = |code, mods| Some(key(code, mods));
    match name {
        "up" => k(Up, 0),
        "down" => k(Down, 0),
        "left" => k(Left, 0),
        "right" => k(Right, 0),
        "enter" | "return" => k(Enter, 0),
        "space" => k(Char(' '), 0),
        "backspace" | "bspace" | "bs" => k(Backspace, 0),
        "ctrl-space" => k(Char(' '), CTRL),
        "ctrl-^" | "ctrl-6" => k(Char('^'), CTRL),
        "ctrl-/" | "ctrl-_" => k(Char('_'), CTRL),
        "ctrl-\\" => k(Char('\\'), CTRL),
        "ctrl-]" => k(Char(']'), CTRL),
        "change" => event(E::Change),
        "backward-eof" => event(E::BackwardEof),
        "start" => event(E::Start),
        "load" => event(E::Load),
        "focus" => event(E::Focus),
        "result" => event(E::Result),
        "result-final" => event(E::ResultFinal),
        "resize" => event(E::Resize),
        "one" => event(E::One),
        "zero" => event(E::Zero),
        "jump" => event(E::Jump),
        "jump-cancel" => event(E::JumpCancel),
        "click-header" => event(E::ClickHeader),
        "click-footer" => event(E::ClickFooter),
        "multi" => event(E::Multi),
        "alt-enter" | "alt-return" => k(Enter, ALT),
        "alt-space" => k(Char(' '), ALT),
        "alt-bs" | "alt-bspace" | "alt-backspace" => k(Backspace, ALT),
        "ctrl-bs" | "ctrl-bspace" | "ctrl-backspace" => k(Char('h'), CTRL),
        "ctrl-alt-bs" | "ctrl-alt-bspace" | "ctrl-alt-backspace" => k(Char('h'), CTRL | ALT),
        "tab" => k(Tab, 0),
        "btab" | "shift-tab" => k(BackTab, 0),
        "esc" => k(Esc, 0),
        "delete" | "del" => k(Delete, 0),
        "home" => k(Home, 0),
        "end" => k(End, 0),
        "insert" => k(Insert, 0),
        "pgup" | "page-up" => k(PageUp, 0),
        "pgdn" | "page-down" => k(PageDown, 0),
        "left-click" => k(Click, 0),
        "right-click" => k(RightClick, 0),
        "shift-left-click" => k(Click, SHIFT),
        "shift-right-click" => k(RightClick, SHIFT),
        "double-click" => k(DoubleClick, 0),
        "scroll-up" => k(ScrollUp, 0),
        "scroll-down" => k(ScrollDown, 0),
        "shift-scroll-up" => k(ScrollUp, SHIFT),
        "shift-scroll-down" => k(ScrollDown, SHIFT),
        "preview-scroll-up" => k(PreviewScrollUp, 0),
        "preview-scroll-down" => k(PreviewScrollDown, 0),
        "f10" => k(F(10), 0),
        "f11" => k(F(11), 0),
        "f12" => k(F(12), 0),
        _ => None,
    }
}

/// `ctrl-`, `alt-` and `shift-` before the name of a key that moves, in the orders the original takes.
fn held(name: &str) -> Option<Trigger> {
    const HELD: &[(&str, u8)] = &[
        ("ctrl-alt-shift-", CTRL | ALT | SHIFT), ("alt-shift-", ALT | SHIFT), ("shift-alt-", ALT | SHIFT),
        ("ctrl-alt-", CTRL | ALT), ("alt-ctrl-", CTRL | ALT), ("ctrl-shift-", CTRL | SHIFT), ("shift-ctrl-", CTRL | SHIFT),
        ("ctrl-", CTRL), ("alt-", ALT), ("shift-", SHIFT),
    ];
    HELD.iter().find_map(|&(prefix, mods)| {
        let rest = name.strip_prefix(prefix)?;
        NAMED.iter().find(|n| n.0 == rest).map(|n| key(n.1, mods))
    })
}

fn every(argument: &str) -> Result<Trigger, String> {
    let seconds = argument.trim().parse::<f64>().ok().filter(|s| s.is_finite() && *s > 0.0);
    let Some(seconds) = seconds else { return Err("every() requires a positive number of seconds".into()) };
    let millis = (seconds.max(0.01) * 1000.0).round();
    if millis > f64::from(i32::MAX) {
        return Err("every() interval is too large".into());
    }
    Ok(Trigger::Event(Event::Every(millis as u32)))
}

/// One key or event, as it is written.
fn chord(written: &str) -> Result<Trigger, String> {
    let lower = written.to_lowercase();
    if let Some(trigger) = fixed(&lower).or_else(|| held(&lower)) {
        return Ok(trigger);
    }
    let unsupported = || format!("unsupported key: {written}");
    if lower.starts_with("every(") && lower.ends_with(')') {
        return every(&written[6..written.len() - 1]);
    }
    let letter = |prefix: &str| lower.strip_prefix(prefix).filter(|r| r.len() == 1).and_then(|r| r.chars().next()).filter(char::is_ascii_lowercase);
    // ctrl-i and ctrl-m cannot be told from tab and enter
    if let Some(c) = letter("ctrl-alt-") {
        return Ok(match c {
            'i' => key(Code::Tab, ALT),
            'm' => key(Code::Enter, ALT),
            c => key(Code::Char(c), CTRL | ALT),
        });
    }
    if let Some(c) = letter("ctrl-") {
        return Ok(match c {
            'i' => key(Code::Tab, 0),
            'm' => key(Code::Enter, 0),
            c => key(Code::Char(c), CTRL),
        });
    }
    let mut chars = written.chars();
    if lower.starts_with("alt-") && written.chars().count() == 5 {
        return Ok(key(Code::Char(chars.nth(4).ok_or_else(unsupported)?), ALT));
    }
    if let Some(n @ b'1'..=b'9') = lower.strip_prefix('f').filter(|r| r.len() == 1).map(|r| r.as_bytes()[0]) {
        return Ok(key(Code::F(n - b'0'), 0));
    }
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok(key(Code::Char(c), 0)),
        _ => Err(unsupported()),
    }
}

/// A list of keys and events separated by commas, each with its name as written. A comma is a key of its own after
/// `alt-`, alone, or doubled. `missing` is the error for an empty list.
pub fn chords(list: &str, missing: &str) -> Result<Vec<(Trigger, String)>, String> {
    if list.is_empty() {
        return Err(missing.into());
    }
    // stands for the comma of "alt-,"
    const COMMA: char = '\u{1}';
    let mut masked = String::new();
    for c in list.chars() {
        let after_alt = c == ',' && masked.len() >= 4 && masked.as_bytes()[masked.len() - 4..].eq_ignore_ascii_case(b"alt-");
        masked.push(if after_alt { COMMA } else { c });
    }
    let mut names: Vec<&str> = masked.split(',').collect();
    if masked == "," || masked.starts_with(",,") || masked.ends_with(",,") || masked.contains(",,,") {
        names.push(",");
    }
    let mut out = Vec::new();
    for name in names.into_iter().filter(|n| !n.is_empty()) {
        // the marks left by the masking of a whole `--bind` stand for the characters they replaced
        let mut written = name.replace(COMMA, ",");
        if written.chars().count() == 5 && written.to_lowercase().starts_with("alt-") {
            written = written.replace('\0', ":").replace('\u{2}', "+");
        }
        out.push((chord(&written)?, written));
    }
    Ok(out)
}

/// The name fzf has for a key, as `$FZF_KEY` gives it.
pub fn key_name(key: Key) -> String {
    if key == Key::ctrl('h') {
        return "ctrl-backspace".into();
    }
    let base = match key.code {
        Code::Char(' ') => "space".into(),
        Code::Char('_') if key.mods & CTRL != 0 => "/".into(),
        Code::Char(c) => c.to_string(),
        Code::Enter => "enter".into(),
        Code::Tab => "tab".into(),
        Code::BackTab => "shift-tab".into(),
        Code::Esc => "esc".into(),
        Code::Backspace => "backspace".into(),
        Code::Up => "up".into(),
        Code::Down => "down".into(),
        Code::Left => "left".into(),
        Code::Right => "right".into(),
        Code::Home => "home".into(),
        Code::End => "end".into(),
        Code::PageUp => "page-up".into(),
        Code::PageDown => "page-down".into(),
        Code::Insert => "insert".into(),
        Code::Delete => "delete".into(),
        Code::F(n) => format!("f{n}"),
        Code::Click => "left-click".into(),
        Code::DoubleClick => "double-click".into(),
        Code::RightClick => "right-click".into(),
        Code::ScrollUp => "scroll-up".into(),
        Code::ScrollDown => "scroll-down".into(),
        Code::PreviewScrollUp => "preview-scroll-up".into(),
        Code::PreviewScrollDown => "preview-scroll-down".into(),
    };
    let mut name = String::new();
    for (bit, prefix) in [(CTRL, "ctrl-"), (ALT, "alt-"), (SHIFT, "shift-")] {
        if key.mods & bit != 0 {
            name += prefix;
        }
    }
    name + &base
}

/* --------------------------------------------------------------------------------------------------------- actions */

const SIMPLE: &[(&str, Kind)] = &[
    ("ignore", Kind::Ignore), ("beginning-of-line", Kind::BeginningOfLine), ("abort", Kind::Abort), ("accept", Kind::Accept),
    ("accept-non-empty", Kind::AcceptNonEmpty), ("accept-or-print-query", Kind::AcceptOrPrintQuery),
    ("print-query", Kind::PrintQuery), ("refresh-preview", Kind::RefreshPreview), ("replace-query", Kind::ReplaceQuery),
    ("backward-char", Kind::BackwardChar), ("backward-delete-char", Kind::BackwardDeleteChar),
    ("backward-delete-char/eof", Kind::BackwardDeleteCharEof), ("backward-word", Kind::BackwardWord),
    ("backward-subword", Kind::BackwardSubWord), ("clear-screen", Kind::ClearScreen), ("delete-char", Kind::DeleteChar),
    ("delete-char/eof", Kind::DeleteCharEof), ("deselect", Kind::Deselect), ("end-of-line", Kind::EndOfLine),
    ("cancel", Kind::Cancel), ("clear-query", Kind::ClearQuery), ("clear-multi", Kind::ClearSelection),
    ("clear-selection", Kind::ClearSelection), ("forward-char", Kind::ForwardChar), ("forward-word", Kind::ForwardWord),
    ("forward-subword", Kind::ForwardSubWord), ("jump", Kind::Jump), ("jump-accept", Kind::JumpAccept),
    ("kill-line", Kind::KillLine), ("kill-word", Kind::KillWord), ("kill-subword", Kind::KillSubWord),
    ("unix-line-discard", Kind::UnixLineDiscard), ("line-discard", Kind::UnixLineDiscard),
    ("unix-word-rubout", Kind::UnixWordRubout), ("word-rubout", Kind::UnixWordRubout), ("yank", Kind::Yank),
    ("backward-kill-word", Kind::BackwardKillWord), ("backward-kill-subword", Kind::BackwardKillSubWord),
    ("toggle-in", Kind::ToggleIn), ("toggle-out", Kind::ToggleOut), ("toggle-all", Kind::ToggleAll),
    ("toggle-search", Kind::ToggleSearch), ("toggle-track", Kind::ToggleTrack),
    ("toggle-track-current", Kind::ToggleTrackCurrent), ("toggle-input", Kind::ToggleInput), ("hide-input", Kind::HideInput),
    ("show-input", Kind::ShowInput), ("toggle-header", Kind::ToggleHeader), ("toggle-wrap", Kind::ToggleWrap),
    ("toggle-wrap-word", Kind::ToggleWrapWord), ("toggle-multi-line", Kind::ToggleMultiLine),
    ("toggle-hscroll", Kind::ToggleHscroll), ("toggle-raw", Kind::ToggleRaw), ("enable-raw", Kind::EnableRaw),
    ("disable-raw", Kind::DisableRaw), ("show-header", Kind::ShowHeader), ("hide-header", Kind::HideHeader),
    ("track", Kind::TrackCurrent), ("track-current", Kind::TrackCurrent), ("untrack-current", Kind::UntrackCurrent),
    ("select", Kind::Select), ("select-all", Kind::SelectAll), ("deselect-all", Kind::DeselectAll), ("close", Kind::Close),
    ("toggle", Kind::Toggle), ("down", Kind::Down), ("down-match", Kind::DownMatch), ("up", Kind::Up),
    ("up-match", Kind::UpMatch), ("first", Kind::First), ("top", Kind::First), ("last", Kind::Last), ("best", Kind::Best),
    ("page-up", Kind::PageUp), ("page-down", Kind::PageDown), ("half-page-up", Kind::HalfPageUp),
    ("half-page-down", Kind::HalfPageDown), ("prev-history", Kind::PrevHistory), ("previous-history", Kind::PrevHistory),
    ("next-history", Kind::NextHistory), ("up-selected", Kind::PrevSelected), ("prev-selected", Kind::PrevSelected),
    ("down-selected", Kind::NextSelected), ("next-selected", Kind::NextSelected), ("show-preview", Kind::ShowPreview),
    ("hide-preview", Kind::HidePreview), ("toggle-preview", Kind::TogglePreview),
    ("toggle-preview-wrap", Kind::TogglePreviewWrap), ("toggle-preview-wrap-word", Kind::TogglePreviewWrapWord),
    ("toggle-sort", Kind::ToggleSort), ("offset-up", Kind::OffsetUp), ("offset-down", Kind::OffsetDown),
    ("offset-middle", Kind::OffsetMiddle), ("preview-top", Kind::PreviewTop), ("preview-bottom", Kind::PreviewBottom),
    ("preview-up", Kind::PreviewUp), ("preview-down", Kind::PreviewDown), ("preview-page-up", Kind::PreviewPageUp),
    ("preview-page-down", Kind::PreviewPageDown), ("preview-half-page-up", Kind::PreviewHalfPageUp),
    ("preview-half-page-down", Kind::PreviewHalfPageDown), ("enable-search", Kind::EnableSearch),
    ("disable-search", Kind::DisableSearch), ("wait", Kind::Wait), ("bell", Kind::Bell), ("exclude", Kind::Exclude),
    ("exclude-multi", Kind::ExcludeMulti), ("bg-cancel", Kind::BgCancel),
];

/// The actions that take an argument.
const TAKING: &[(&str, Kind)] = &[
    ("become", Kind::Become), ("reload", Kind::Reload), ("reload-sync", Kind::ReloadSync), ("unbind", Kind::Unbind),
    ("rebind", Kind::Rebind), ("toggle-bind", Kind::ToggleBind), ("preview", Kind::Preview),
    ("change-header", Kind::ChangeHeader), ("change-header-lines", Kind::ChangeHeaderLines),
    ("change-footer", Kind::ChangeFooter), ("change-list-label", Kind::ChangeListLabel),
    ("change-border-label", Kind::ChangeBorderLabel), ("change-preview-label", Kind::ChangePreviewLabel),
    ("change-input-label", Kind::ChangeInputLabel), ("change-header-label", Kind::ChangeHeaderLabel),
    ("change-footer-label", Kind::ChangeFooterLabel), ("change-info-command", Kind::ChangeInfoCommand),
    ("change-ghost", Kind::ChangeGhost), ("change-pointer", Kind::ChangePointer),
    ("change-preview-window", Kind::ChangePreviewWindow), ("change-preview", Kind::ChangePreview),
    ("change-prompt", Kind::ChangePrompt), ("change-query", Kind::ChangeQuery), ("change-multi", Kind::ChangeMulti),
    ("change-nth", Kind::ChangeNth), ("change-with-nth", Kind::ChangeWithNth), ("pos", Kind::Position),
    ("execute", Kind::Execute), ("execute-silent", Kind::ExecuteSilent), ("execute-multi", Kind::ExecuteMulti),
    ("print", Kind::Print), ("put", Kind::Put), ("transform", Kind::Transform),
    ("transform-list-label", Kind::TransformListLabel), ("transform-border-label", Kind::TransformBorderLabel),
    ("transform-preview-label", Kind::TransformPreviewLabel), ("transform-input-label", Kind::TransformInputLabel),
    ("transform-header-label", Kind::TransformHeaderLabel), ("transform-footer-label", Kind::TransformFooterLabel),
    ("transform-info-command", Kind::TransformInfoCommand), ("transform-footer", Kind::TransformFooter),
    ("transform-header", Kind::TransformHeader), ("transform-header-lines", Kind::TransformHeaderLines),
    ("transform-ghost", Kind::TransformGhost), ("transform-nth", Kind::TransformNth),
    ("transform-with-nth", Kind::TransformWithNth), ("transform-pointer", Kind::TransformPointer),
    ("transform-prompt", Kind::TransformPrompt), ("transform-query", Kind::TransformQuery),
    ("transform-search", Kind::TransformSearch), ("bg-transform", Kind::BgTransform),
    ("bg-transform-list-label", Kind::BgTransformListLabel), ("bg-transform-border-label", Kind::BgTransformBorderLabel),
    ("bg-transform-preview-label", Kind::BgTransformPreviewLabel), ("bg-transform-input-label", Kind::BgTransformInputLabel),
    ("bg-transform-header-label", Kind::BgTransformHeaderLabel), ("bg-transform-footer-label", Kind::BgTransformFooterLabel),
    ("bg-transform-info-command", Kind::BgTransformInfoCommand), ("bg-transform-footer", Kind::BgTransformFooter),
    ("bg-transform-header", Kind::BgTransformHeader), ("bg-transform-header-lines", Kind::BgTransformHeaderLines),
    ("bg-transform-ghost", Kind::BgTransformGhost), ("bg-transform-nth", Kind::BgTransformNth),
    ("bg-transform-with-nth", Kind::BgTransformWithNth), ("bg-transform-pointer", Kind::BgTransformPointer),
    ("bg-transform-prompt", Kind::BgTransformPrompt), ("bg-transform-query", Kind::BgTransformQuery),
    ("bg-transform-search", Kind::BgTransformSearch), ("trigger", Kind::Trigger), ("search", Kind::Search),
];

/// The length of the name of an action with an argument at the start of `text`, tried in the order of the original.
fn argument_taker(text: &[u8]) -> Option<usize> {
    const FIRST: &[&str] = &["become", "execute-multi", "execute-silent", "execute", "reload-sync", "reload", "preview"];
    const CHANGES: &[&str] = &["change-", "bg-transform-", "transform-"];
    const CHANGED: &[&str] = &[
        "query", "prompt", "border-label", "list-label", "preview-label", "input-label", "header-label", "footer-label",
        "header-lines", "header", "footer", "search", "with-nth", "nth", "pointer", "ghost", "info-command",
    ];
    const LAST: &[&str] = &[
        "bg-transform", "transform", "change-preview-window", "change-preview", "change-multi", "rebind", "unbind", "toggle-bind",
        "pos", "put", "print", "search", "trigger",
    ];
    let starts = |at: usize, name: &str| text.get(at..at + name.len()).is_some_and(|t| t.eq_ignore_ascii_case(name.as_bytes()));
    let one = |names: &[&str]| names.iter().find(|n| starts(0, n)).map(|n| n.len());
    one(FIRST)
        .or_else(|| CHANGES.iter().filter(|c| starts(0, c)).find_map(|c| CHANGED.iter().find(|n| starts(c.len(), n)).map(|n| c.len() + n.len())))
        .or_else(|| one(LAST))
}

/// The text with the arguments of actions blanked out, so that it can be cut at `,`, `+` and `:`. As long as the text.
fn mask(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        let found = (0..rest.len()).filter(|&i| matches!(rest[i], b':' | b'+')).find_map(|i| argument_taker(&rest[i + 1..]).map(|n| i + 1 + n));
        let Some(end) = found else { break };
        out.extend_from_slice(&rest[..end]);
        rest = &rest[end..];
        let Some(&open) = rest.first() else { break };
        let close = match open {
            b':' => {
                out.resize(bytes.len(), b' ');
                rest = &[];
                break;
            }
            b'(' => b')',
            b'{' => b'}',
            b'[' => b']',
            b'<' => b'>',
            b'~' | b'!' | b'@' | b'#' | b'$' | b'%' | b'^' | b'&' | b'*' | b';' | b'/' | b'|' => open,
            _ => continue,
        };
        // the first closing sign that ends the action
        let closed = (1..rest.len()).find(|&i| rest[i] == close && matches!(rest.get(i + 1), None | Some(b'+' | b',')));
        let Some(closed) = closed else { break };
        out.resize(out.len() + closed + 1, b' ');
        rest = &rest[closed + 1..];
    }
    out.extend_from_slice(rest);
    // what stands for ':', ',' and '+' where they are keys
    for (pattern, marked) in [(&b",,,"[..], &b",\x01,"[..]), (b",:,", b",\0,"), (b"::", b"\0:"), (b",:", b"\x01:"), (b"+:", b"\x02:")] {
        let mut i = 0;
        while i + pattern.len() <= out.len() {
            if out[i..].starts_with(pattern) {
                out[i..i + marked.len()].copy_from_slice(marked);
                i += pattern.len();
            } else {
                i += 1;
            }
        }
    }
    out
}

/// `masked` cut at `at`, with the same pieces of `original`.
fn cut<'a>(masked: &'a [u8], original: &'a str, at: u8) -> impl Iterator<Item = (&'a [u8], &'a str)> {
    let mut start = 0;
    masked.split(move |&b| b == at).map(move |piece| {
        let from = start;
        start += piece.len() + 1;
        (piece, &original[from..from + piece.len()])
    })
}

/// The leading letters and dashes: the name of an action.
fn name_length(spec: &str) -> usize {
    spec.bytes().take_while(|b| b.is_ascii_alphabetic() || *b == b'-').count()
}

fn taking(spec: &str) -> Option<Kind> {
    if mask(&format!(":{spec}"))[1..] == *spec.as_bytes() {
        return None;
    }
    let name = &spec[..name_length(spec)];
    TAKING.iter().find(|t| t.0 == name.to_ascii_lowercase()).map(|t| t.1)
}

/// The actions of one binding, added to `before` when the list starts with `+`. `put` is allowed for a key that can be
/// typed.
fn action_list(masked: &[u8], original: &str, before: Vec<Action>, put: bool) -> Result<Vec<Action>, String> {
    let specs: Vec<&str> = cut(masked, original, b'+').map(|p| p.1).collect();
    let mut actions: Vec<Action> = Vec::new();
    let mut before = Some(before);
    let mut held = String::new();
    for (i, &part) in specs.iter().enumerate() {
        let spec = format!("{held}{part}");
        let lower = spec.to_ascii_lowercase();
        held.clear();
        if let Some(&(_, kind)) = SIMPLE.iter().find(|s| s.0 == lower) {
            actions.push(Action::new(kind));
        } else if lower == "toggle-down" || lower == "toggle-up" {
            actions.push(Action::new(Kind::Toggle));
            actions.push(Action::new(if lower == "toggle-down" { Kind::Down } else { Kind::Up }));
        } else if lower == "put" {
            if !put {
                return Err("unable to put non-printable character".into());
            }
            actions.push(Action::new(Kind::Char));
        } else if let Some(kind) = taking(&spec) {
            let name = name_length(&spec);
            let arg = if spec.as_bytes()[name..].first() == Some(&b':') {
                // the argument goes on to the end of the list
                if i + 1 < specs.len() {
                    held = spec + "+";
                    continue;
                }
                spec[name + 1..].to_string()
            } else {
                spec.get(name + 1..spec.len() - 1).unwrap_or_default().to_string()
            };
            match kind {
                Kind::Unbind | Kind::Rebind | Kind::ToggleBind => {
                    chords(&arg, &format!("{} target required", &spec[..name]))?;
                }
                Kind::ChangePreviewWindow => {
                    let mut window = PreviewWindow::default();
                    arg.split('|').try_for_each(|a| window.parse(a))?;
                }
                _ => {}
            }
            actions.push(Action { kind, arg });
        } else if i == 0 && spec.is_empty() {
            actions = before.take().unwrap_or_default();
        } else if lower == "change-multi" {
            actions.push(Action::new(Kind::ChangeMulti));
        } else {
            return Err(format!("unknown action: {spec}"));
        }
    }
    Ok(actions)
}

/// A list of actions on its own, as `transform` gets it.
pub fn actions(text: &str, put: bool) -> Result<Vec<Action>, String> {
    let masked = mask(&format!(":{text}"));
    action_list(&masked[1..], text, Vec::new(), put)
}

/// Whether `put` may be bound to it.
fn printable(trigger: Trigger) -> bool {
    matches!(trigger, Trigger::Key(Key { code: Code::Char(_), mods: 0 }))
}

/// Adds the bindings of one `--bind` to those given before.
pub fn parse(map: &mut Keymap, text: &str) -> Result<(), String> {
    let masked = mask(text);
    let mut waiting: Vec<String> = Vec::new();
    for (pair, original) in cut(&masked, text, b',') {
        let colon = pair.iter().position(|&b| b == b':');
        let named = &pair[..colon.unwrap_or(pair.len())];
        if named.is_empty() {
            return Err("key name required".into());
        }
        // the names as masked: what stands for ':', ',' and '+' is to be seen in them
        waiting.push(String::from_utf8_lossy(named).into_owned());
        let Some(colon) = colon else { continue };
        for name in waiting.drain(..) {
            let trigger = match &*name {
                "\0" => key(Code::Char(':'), 0),
                "\x01" => key(Code::Char(','), 0),
                "\x02" => key(Code::Char('+'), 0),
                name => chords(name, "key name required")?.first().ok_or("key name required")?.0,
            };
            let before = map.remove(&trigger).unwrap_or_default();
            let list = action_list(&pair[colon + 1..], &original[colon + 1..], before, printable(trigger))?;
            map.insert(trigger, list);
        }
    }
    if !waiting.is_empty() {
        return Err(format!("bind action not specified: {}", waiting.join(", ")));
    }
    Ok(())
}

/// The first thing in the user's bindings that needs a part of fzf that is not there yet, by its name.
pub fn unported(user: &Keymap) -> Option<String> {
    let mut found: Vec<String> = user
        .iter()
        .flat_map(|(trigger, list)| {
            let event = match trigger {
                Trigger::Event(Event::Every(_)) => Some("every".to_string()),
                Trigger::Event(Event::ClickHeader) => Some("click-header".to_string()),
                Trigger::Event(Event::ClickFooter) => Some("click-footer".to_string()),
                _ => None,
            };
            event.into_iter().chain(list.iter().filter(|a| a.kind.unported()).map(|a| a.kind.name()))
        })
        .collect();
    found.sort();
    found.into_iter().next()
}

/* -------------------------------------------------------------------------------------------------------- defaults */

/// The keys that are bound without `--bind`.
fn defaults() -> Keymap {
    use Code::*;
    use Kind as K;
    let k = |code, mods| key(code, mods);
    let c = |c| key(Char(c), CTRL);
    let alt = |c| key(Char(c), ALT);
    let bound: &[(Trigger, K)] = &[
        (c('a'), K::BeginningOfLine), (c('b'), K::BackwardChar), (c('c'), K::Abort), (c('g'), K::Abort), (c('q'), K::Abort),
        (k(Esc, 0), K::Abort), (c('d'), K::DeleteCharEof), (c('e'), K::EndOfLine), (c('f'), K::ForwardChar),
        (k(Backspace, 0), K::BackwardDeleteChar), (c('h'), K::BackwardDeleteChar), (k(Tab, 0), K::ToggleDown),
        (k(BackTab, 0), K::ToggleUp), (c('j'), K::Down), (c('k'), K::Up), (c('l'), K::ClearScreen), (k(Enter, 0), K::Accept),
        (c('n'), K::DownMatch), (k(Down, ALT), K::DownMatch), (c('p'), K::UpMatch), (k(Up, ALT), K::UpMatch),
        (c('u'), K::UnixLineDiscard), (c('w'), K::UnixWordRubout), (c('y'), K::Yank), (c('z'), K::SigStop),
        (c('_'), K::ToggleWrapWord), (alt('/'), K::ToggleWrapWord), (alt('b'), K::BackwardWord),
        (k(Left, SHIFT), K::BackwardWord), (k(Left, ALT), K::BackwardWord), (alt('f'), K::ForwardWord),
        (k(Right, SHIFT), K::ForwardWord), (k(Right, ALT), K::ForwardWord), (alt('d'), K::KillWord),
        (k(Backspace, ALT), K::BackwardKillWord), (k(Up, 0), K::Up), (k(Down, 0), K::Down), (k(Left, 0), K::BackwardChar),
        (k(Right, 0), K::ForwardChar), (k(Home, 0), K::BeginningOfLine), (k(End, 0), K::EndOfLine),
        (k(Delete, 0), K::DeleteChar), (k(PageUp, 0), K::PageUp), (k(PageDown, 0), K::PageDown), (k(Up, SHIFT), K::PreviewUp),
        (k(Down, SHIFT), K::PreviewDown), (k(Click, 0), K::Click), (k(RightClick, 0), K::Toggle), (k(Click, SHIFT), K::Toggle),
        (k(RightClick, SHIFT), K::Toggle), (k(ScrollUp, 0), K::Up), (k(ScrollDown, 0), K::Down),
        (k(PreviewScrollUp, 0), K::PreviewUp), (k(PreviewScrollDown, 0), K::PreviewDown),
    ];
    let mut map: Keymap = bound.iter().map(|&(t, kind)| (t, vec![Action::new(kind)])).collect();
    map.insert(k(ScrollUp, SHIFT), vec![Action::new(K::Toggle), Action::new(K::Up)]);
    map.insert(k(ScrollDown, SHIFT), vec![Action::new(K::Toggle), Action::new(K::Down)]);
    map
}

/// The defaults with the user's bindings over them. Actions that change whether there is a preview go first in their
/// lists; a double click that is not bound does what enter does.
pub fn merged(user: &Keymap) -> Keymap {
    use Kind as K;
    let mut map = defaults();
    for (&trigger, list) in user {
        let mut list = list.clone();
        list.sort_by_key(|a| !matches!(a.kind, K::TogglePreview | K::ShowPreview | K::HidePreview | K::ChangePreviewWindow));
        map.insert(trigger, list);
    }
    let double = key(Code::DoubleClick, 0);
    if !map.contains_key(&double) {
        if let Some(enter) = map.get(&key(Code::Enter, 0)).cloned() {
            map.insert(double, enter);
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound(text: &str) -> Result<Vec<(Trigger, Vec<(Kind, String)>)>, String> {
        let mut map = Keymap::new();
        parse(&mut map, text)?;
        let mut out: Vec<_> = map.into_iter().map(|(t, l)| (t, l.into_iter().map(|a| (a.kind, a.arg)).collect::<Vec<_>>())).collect();
        out.sort_by_key(|(t, _)| format!("{t:?}"));
        Ok(out)
    }

    fn one(text: &str) -> Vec<(Kind, String)> {
        let mut all = bound(text).expect(text);
        assert_eq!(all.len(), 1, "{text}");
        all.remove(0).1
    }

    #[test]
    fn names_of_keys() {
        let get = |name: &str| chord(name).ok();
        assert_eq!(get("ctrl-t"), Some(key(Code::Char('t'), CTRL)));
        assert_eq!(get("CTRL-M"), Some(key(Code::Enter, 0)));
        assert_eq!(get("f10"), Some(key(Code::F(10), 0)));
        assert_eq!(get("F2"), Some(key(Code::F(2), 0)));
        assert_eq!(get("alt-A"), Some(key(Code::Char('A'), ALT)));
        assert_eq!(get("shift-up"), Some(key(Code::Up, SHIFT)));
        assert_eq!(get("alt-ctrl-page-up"), Some(key(Code::PageUp, CTRL | ALT)));
        assert_eq!(get("ctrl-alt-x"), Some(key(Code::Char('x'), CTRL | ALT)));
        assert_eq!(get("X"), Some(key(Code::Char('X'), 0)));
        assert_eq!(get("ł"), Some(key(Code::Char('ł'), 0)));
        assert_eq!(get("Load"), Some(Trigger::Event(Event::Load)));
        assert_eq!(get("every(1.5)"), Some(Trigger::Event(Event::Every(1500))));
        for wrong in ["nope", "escape", "ctrl-1", "f13", "alt-ab"] {
            assert_eq!(chord(wrong), Err(format!("unsupported key: {wrong}")));
        }
        let list = |l: &str| chords(l, "?").unwrap().into_iter().map(|c| c.1).collect::<Vec<_>>();
        assert_eq!(list("a,,b"), ["a", "b"]);
        assert_eq!(list(",,a"), ["a", ","]);
        assert_eq!(list("alt-,,x"), ["alt-,", "x"]);
    }

    #[test]
    fn arguments_may_hold_what_separates() {
        use Kind::*;
        let s = String::new;
        assert_eq!(one("a:execute(echo (1,2) x+y)+abort"), [(Execute, "echo (1,2) x+y".into()), (Abort, s())]);
        // the first closing sign before a `+` ends the argument, as in the original
        assert_eq!(bound("a:execute(echo (1)+x)+abort"), Err("unknown action: x)".into()));
        for text in ["a:reload~x,y~", "a:reload[x,y]", "a:reload<x,y>", "a:reload;x,y;", "a:reload|x,y|", "a:reload:x,y", "a:RELOAD{x,y}"] {
            assert_eq!(one(text), [(Reload, "x,y".into())], "{text}");
        }
        assert_eq!(one("a:execute:a+b,c:d"), [(Execute, "a+b,c:d".into())]);
        assert_eq!(one("a:change-prompt(łąka> )+put(+)"), [(ChangePrompt, "łąka> ".into()), (Put, "+".into())]);
        assert_eq!(one("a:toggle-down"), [(Toggle, s()), (Down, s())]);
        assert_eq!(one("a:up,a:+down"), [(Up, s()), (Down, s())]);
        assert_eq!(one("a:+down"), [(Down, s())]);
        assert_eq!(bound("a,b:up").unwrap().len(), 2);
        for (text, mark) in [("::up", ':'), (",:up", ','), ("x:up,,:up", ','), ("+:up", '+')] {
            assert!(bound(text).unwrap().iter().any(|b| b.0 == key(Code::Char(mark), 0)), "{text}");
        }
        assert_eq!(bound("alt-::up").unwrap()[0].0, key(Code::Char(':'), ALT));
    }

    #[test]
    fn errors_are_worded_as_the_original_words_them() {
        for (text, error) in [
            ("a:foo", "unknown action: foo"),
            ("a", "bind action not specified: a"),
            ("a,b", "bind action not specified: a, b"),
            (":abort", "key name required"),
            ("a:execute(x", "unknown action: execute(x"),
            ("a:execute", "unknown action: execute"),
            ("a:abort+", "unknown action: "),
            ("a:abort,,", "key name required"),
            ("tab:put", "unable to put non-printable character"),
            ("a:unbind(zz)", "unsupported key: zz"),
            ("a:unbind()", "unbind target required"),
        ] {
            assert_eq!(bound(text), Err(error.into()), "{text}");
        }
        assert!(bound("a:execute()+abort").is_ok());
        assert!(bound("space:put").is_ok());
    }

    #[test]
    fn names_of_actions() {
        assert_eq!(Kind::BackwardDeleteCharEof.name(), "backward-delete-char-eof");
        assert_eq!(Kind::Up.name(), "up");
    }
}
