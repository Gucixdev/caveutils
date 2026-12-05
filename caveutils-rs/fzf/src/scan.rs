//! Finding bytes, sixteen at a time where the processor can (SSE2 is part of every x86-64).

/// The position of the first byte equal to `a` or to `b`.
#[cfg(target_arch = "x86_64")]
#[inline]
pub fn find2(hay: &[u8], a: u8, b: u8) -> Option<usize> {
    use std::arch::x86_64::{__m128i, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8};

    let len = hay.len();
    if len < 16 {
        return hay.iter().position(|&c| c == a || c == b);
    }
    // SAFETY: SSE2 is in the x86-64 baseline, and every load below reads 16 bytes that start at most at len - 16.
    unsafe {
        let (va, vb) = (_mm_set1_epi8(a as i8), _mm_set1_epi8(b as i8));
        let hits = |at: usize| {
            let v = _mm_loadu_si128(hay.as_ptr().add(at) as *const __m128i);
            _mm_movemask_epi8(_mm_or_si128(_mm_cmpeq_epi8(v, va), _mm_cmpeq_epi8(v, vb))) as u32
        };
        let mut at = 0;
        while at + 16 <= len {
            let m = hits(at);
            if m != 0 {
                return Some(at + m.trailing_zeros() as usize);
            }
            at += 16;
        }
        if at < len {
            // the last 16 bytes overlap what was looked at already, where nothing was found
            let m = hits(len - 16);
            if m != 0 {
                return Some(len - 16 + m.trailing_zeros() as usize);
            }
        }
    }
    None
}

#[cfg(not(target_arch = "x86_64"))]
pub fn find2(hay: &[u8], a: u8, b: u8) -> Option<usize> {
    hay.iter().position(|&c| c == a || c == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agrees_with_the_plain_loop_at_every_length_and_place() {
        for len in 0..70 {
            for at in 0..len {
                let mut hay = vec![b'.'; len];
                hay[at] = if at % 2 == 0 { b'a' } else { b'A' };
                assert_eq!(find2(&hay, b'a', b'A'), Some(at), "len {len} at {at}");
                assert_eq!(find2(&hay[at + 1..], b'a', b'A'), None);
            }
            assert_eq!(find2(&vec![b'.'; len], b'a', b'A'), None);
        }
    }
}
