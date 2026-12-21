//! The contexts kept for the next run (`-S`): which are open, which is on the screen, and where each one is. Names are
//! bytes, so the file is NUL-separated, not lines.

use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use crate::contexts::CONTEXTS;

const MAGIC: &[u8] = b"nnn-rs session 1";

pub struct Saved {
    pub active: usize,
    pub contexts: Vec<Place>,
}

/// One context: its number (0 to 7), what it shows, where it is and the name the cursor was on.
pub struct Place {
    pub which: usize,
    pub hidden: bool,
    pub links: bool,
    pub directory: PathBuf,
    pub hover: Vec<u8>,
}

pub fn encode(saved: &Saved) -> Vec<u8> {
    let mut out = Vec::new();
    let mut field = |bytes: &[u8]| {
        out.extend_from_slice(bytes);
        out.push(0);
    };
    field(MAGIC);
    field(saved.active.to_string().as_bytes());
    for place in &saved.contexts {
        field(place.which.to_string().as_bytes());
        field(if place.hidden { b"1" } else { b"0" });
        field(if place.links { b"1" } else { b"0" });
        field(place.directory.as_os_str().as_bytes());
        field(&place.hover);
    }
    out
}

/// None for anything that is not a session as `encode` writes it.
pub fn decode(bytes: &[u8]) -> Option<Saved> {
    let mut fields = bytes.strip_suffix(&[0])?.split(|&b| b == 0);
    if fields.next()? != MAGIC {
        return None;
    }
    let number = |field: &[u8]| std::str::from_utf8(field).ok()?.parse::<usize>().ok().filter(|&n| n < CONTEXTS);
    let flag = |field: &[u8]| match field {
        b"0" => Some(false),
        b"1" => Some(true),
        _ => None,
    };
    let active = number(fields.next()?)?;
    let mut contexts: Vec<Place> = Vec::new();
    while let Some(which) = fields.next() {
        let which = number(which)?;
        let (hidden, links) = (flag(fields.next()?)?, flag(fields.next()?)?);
        let directory = PathBuf::from(std::ffi::OsString::from_vec(fields.next()?.to_vec()));
        let hover = fields.next()?.to_vec();
        if contexts.iter().any(|p| p.which == which) || !directory.is_absolute() {
            return None;
        }
        contexts.push(Place { which, hidden, links, directory, hover });
    }
    contexts.iter().any(|p| p.which == active).then_some(Saved { active, contexts })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(which: usize, directory: &[u8], hover: &[u8]) -> Place {
        Place { which, hidden: which == 1, links: true, directory: PathBuf::from(std::ffi::OsString::from_vec(directory.to_vec())), hover: hover.to_vec() }
    }

    #[test]
    fn what_is_written_is_read_back() {
        let saved = Saved { active: 1, contexts: vec![place(0, b"/a b", b"x\ny"), place(1, b"/tmp", b""), place(7, b"/\xff", b"\t")] };
        let back = decode(&encode(&saved)).expect("a session");
        assert_eq!(back.active, 1);
        assert_eq!(back.contexts.len(), 3);
        assert_eq!((back.contexts[0].directory.as_os_str().as_bytes(), back.contexts[0].hover.as_slice()), (&b"/a b"[..], &b"x\ny"[..]));
        assert_eq!((back.contexts[1].hidden, back.contexts[2].which, back.contexts[2].directory.as_os_str().as_bytes()), (true, 7, &b"/\xff"[..]));
    }

    #[test]
    fn what_is_not_a_session_is_not_read() {
        let one = Saved { active: 0, contexts: vec![place(0, b"/", b"")] };
        let good = encode(&one);
        assert!(decode(&good).is_some());
        assert!(decode(b"").is_none() && decode(b"nnn-rs session 1").is_none() && decode(b"other\0").is_none());
        // an active context that is not in the file, a number past the last context, a relative directory, a context twice
        assert!(decode(&encode(&Saved { active: 3, contexts: vec![place(0, b"/", b"")] })).is_none());
        assert!(decode(&encode(&Saved { active: 0, contexts: vec![place(8, b"/", b"")] })).is_none());
        assert!(decode(&encode(&Saved { active: 0, contexts: vec![place(0, b"rel", b"")] })).is_none());
        assert!(decode(&encode(&Saved { active: 0, contexts: vec![place(0, b"/", b""), place(0, b"/", b"")] })).is_none());
        assert!(decode(&good[..good.len() - 2]).is_none());
    }
}
