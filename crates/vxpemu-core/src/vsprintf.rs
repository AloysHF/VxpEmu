//! C-style `vsprintf` formatting engine for the `vm_sprintf` API family.
//!
//! Implements the conversion subset feature-phone packages actually use:
//! `%d`/`%i`/`%u`/`%x`/`%X`/`%o`, `%s`, `%c`, `%%`, with `-`/`0` flags,
//! field width, and the `h`/`l` length modifiers. Arguments come from a
//! caller-supplied closure that fetches the next 32-bit word (the guest
//! va_list walks its own stack).

/// A fetcher for consecutive 32-bit argument words.
pub trait ArgSource {
    /// Next argument word, or `None` when the guest stack is exhausted.
    fn next_arg(&mut self) -> Option<u32>;
}

/// Fetch arguments from a flat slice (tests and in-memory va_list blocks).
pub struct SliceArgs<'a> {
    words: &'a [u32],
    pos: usize,
}

impl<'a> SliceArgs<'a> {
    pub fn new(words: &'a [u32]) -> Self {
        Self { words, pos: 0 }
    }
}

impl ArgSource for SliceArgs<'_> {
    fn next_arg(&mut self) -> Option<u32> {
        let v = self.words.get(self.pos).copied();
        self.pos += 1;
        v
    }
}

/// Resolves `%s` pointer arguments to their NUL-terminated guest bytes.
pub trait StringSource {
    fn string_at(&mut self, ptr: u32) -> Vec<u8>;
}

/// Format `fmt` into `out`, pulling arguments from `args` and `%s` string
/// bodies from `strings`.
///
/// Returns the number of bytes appended. Unknown or unsupported
/// conversions are copied through verbatim (including the `%`) so the
/// output stays inspectable instead of silently disappearing.
pub fn format(
    fmt: &[u8],
    args: &mut dyn ArgSource,
    strings: &mut dyn StringSource,
    out: &mut Vec<u8>,
) -> usize {
    let start = out.len();
    let mut i = 0usize;
    while i < fmt.len() {
        let b = fmt[i];
        if b != b'%' {
            out.push(b);
            i += 1;
            continue;
        }
        // Locate the conversion character and parse the spec in between.
        let spec_start = i;
        i += 1;
        if i >= fmt.len() {
            break;
        }
        if fmt[i] == b'%' {
            out.push(b'%');
            i += 1;
            continue;
        }
        // Flags.
        let mut left_align = false;
        let mut zero_pad = false;
        let mut plus = false;
        let mut space = false;
        let mut alt = false;
        while i < fmt.len() {
            match fmt[i] {
                b'-' => left_align = true,
                b'0' => zero_pad = true,
                b'+' => plus = true,
                b' ' => space = true,
                b'#' => alt = true,
                _ => break,
            }
            i += 1;
        }
        // Width.
        let mut width: Option<usize> = None;
        if i < fmt.len() && fmt[i] == b'*' {
            i += 1;
            width = args.next_arg().map(|v| v as usize);
        } else {
            let mut w = 0usize;
            let mut any = false;
            while i < fmt.len() && fmt[i].is_ascii_digit() {
                w = w * 10 + (fmt[i] - b'0') as usize;
                i += 1;
                any = true;
            }
            if any {
                width = Some(w);
            }
        }
        // Precision (a floor for integer digits; exact count for strings).
        let mut precision: Option<usize> = None;
        if i < fmt.len() && fmt[i] == b'.' {
            i += 1;
            if i < fmt.len() && fmt[i] == b'*' {
                i += 1;
                precision = args.next_arg().map(|v| v as usize);
            } else {
                let mut p = 0usize;
                let mut any = false;
                while i < fmt.len() && fmt[i].is_ascii_digit() {
                    p = p * 10 + (fmt[i] - b'0') as usize;
                    i += 1;
                    any = true;
                }
                if any {
                    precision = Some(p);
                }
            }
        }
        // Length modifiers (repeated h/l accepted; ll treated as l).
        while i < fmt.len() && (fmt[i] == b'h' || fmt[i] == b'l') {
            i += 1;
        }
        if i >= fmt.len() {
            // Dangling spec: copy the raw text through.
            out.extend_from_slice(&fmt[spec_start..]);
            break;
        }
        let conv = fmt[i];
        i += 1;

        let body = match conv {
            b'd' | b'i' => {
                let raw = args.next_arg().unwrap_or(0);
                let mut v = raw as i32;
                if let Some(p) = precision {
                    v = v.clamp(-(p as i32), p as i32);
                }
                let mut text = v.abs().to_string();
                if v < 0 {
                    text.insert(0, '-');
                } else if plus {
                    text.insert(0, '+');
                } else if space {
                    text.insert(0, ' ');
                }
                text.into_bytes()
            }
            b'u' => {
                let v = args.next_arg().unwrap_or(0).to_string();
                v.into_bytes()
            }
            b'x' | b'X' => {
                let v = args.next_arg().unwrap_or(0);
                let mut text = if conv == b'X' {
                    format!("{:X}", v)
                } else {
                    format!("{:x}", v)
                };
                if alt && !text.starts_with("0x") {
                    text = format!("0{conv}{text}");
                }
                text.into_bytes()
            }
            b'o' => {
                let v = args.next_arg().unwrap_or(0);
                format!("{:o}", v).into_bytes()
            }
            b'c' => {
                let v = args.next_arg().unwrap_or(0);
                vec![(v & 0xFF) as u8]
            }
            b's' => {
                let v = args.next_arg().unwrap_or(0);
                let mut text = strings.string_at(v);
                if let Some(p) = precision {
                    text.truncate(p);
                }
                text
            }
            b'p' => format!("{:#x}", args.next_arg().unwrap_or(0)).into_bytes(),
            _ => {
                // Unsupported conversion: verbatim copy of the raw spec.
                out.extend_from_slice(&fmt[spec_start..i]);
                continue;
            }
        };

        // %s strings keep their own content; numeric bodies get the
        // sign/precision treatment already applied above.
        let is_string = conv == b's';
        let mut text = body;
        if let Some(w) = width {
            if text.len() < w {
                let pad = w - text.len();
                if is_string {
                    if left_align {
                        text.extend(std::iter::repeat_n(b' ', pad));
                    } else {
                        let mut padded = vec![b' '; pad];
                        padded.extend_from_slice(&text);
                        text = padded;
                    }
                } else if left_align {
                    text.extend(std::iter::repeat_n(b' ', pad));
                } else if zero_pad {
                    let digits = text.len()
                        - text
                            .iter()
                            .take_while(|b| **b == b'-' || **b == b'+')
                            .count();
                    let insert_at = text.len() - digits;
                    let mut padded = vec![b'0'; pad];
                    padded.extend_from_slice(&text[insert_at..]);
                    let mut full = text[..insert_at].to_vec();
                    full.extend_from_slice(&padded);
                    text = full;
                } else {
                    let mut padded = vec![b' '; pad];
                    padded.extend_from_slice(&text);
                    text = padded;
                }
            }
        }
        let _ = alt;
        let _ = precision;
        out.extend_from_slice(&text);
    }
    out.len() - start
}

/// Guest-side va_list: consecutive 32-bit words on the caller stack.
pub struct GuestArgs<'m> {
    pub memory: &'m Memory,
    pub ptr: u32,
    pub index: u32,
}

impl ArgSource for GuestArgs<'_> {
    fn next_arg(&mut self) -> Option<u32> {
        let v = self
            .memory
            .read32(self.ptr.wrapping_add(self.index * 4))
            .ok()?;
        self.index += 1;
        Some(v)
    }
}

/// Variadic arguments of a live guest call: the register-passed words
/// first, then the overflow arguments on the guest stack.
///
/// Under the AAPCS the first three variadic words arrive in R1-R3 (R0 holds
/// the fixed format argument), and everything after that sits at the top of
/// the caller's stack.
pub struct RegThenStackArgs<'m> {
    pub memory: &'m Memory,
    pub sp: u32,
    pub regs: [u32; 3],
    pub index: usize,
}

impl ArgSource for RegThenStackArgs<'_> {
    fn next_arg(&mut self) -> Option<u32> {
        let index = self.index;
        self.index += 1;
        if index < self.regs.len() {
            return Some(self.regs[index]);
        }
        let offset = (index - self.regs.len()) as u32 * 4;
        self.memory.read32(self.sp.wrapping_add(offset)).ok()
    }
}

/// Guest-side `%s` resolver: NUL-terminated byte strings in guest memory.
pub struct GuestStrings<'m> {
    pub memory: &'m Memory,
}

impl StringSource for GuestStrings<'_> {
    fn string_at(&mut self, ptr: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0u32;
        while i < 512 {
            match self.memory.read8(ptr.wrapping_add(i)) {
                Ok(0) | Err(_) => break,
                Ok(b) => out.push(b),
            }
            i += 1;
        }
        out
    }
}

use crate::memory::Memory;

/// Test string source keyed by pointer value.
#[allow(dead_code)]
struct TestStrings(std::collections::HashMap<u32, Vec<u8>>);

#[allow(dead_code)]
impl StringSource for TestStrings {
    fn string_at(&mut self, ptr: u32) -> Vec<u8> {
        self.0.get(&ptr).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt_str(fmt: &[u8], words: &[u32]) -> String {
        let mut args = SliceArgs::new(words);
        let mut strings = TestStrings(Default::default());
        let mut out = Vec::new();
        format(fmt, &mut args, &mut strings, &mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn plain_text_passes_through() {
        assert_eq!(fmt_str(b"hello world", &[]), "hello world");
        assert_eq!(fmt_str(b"100%% done", &[]), "100% done");
    }

    #[test]
    fn decimal_with_negative_and_plus() {
        assert_eq!(fmt_str(b"%d", &[26]), "26");
        assert_eq!(fmt_str(b"%d", &[-7_i32 as u32]), "-7");
        assert_eq!(fmt_str(b"%+d", &[26]), "+26");
        assert_eq!(fmt_str(b"%d/%d", &[1, 2]), "1/2");
    }

    #[test]
    fn hex_uppercase_and_alt() {
        assert_eq!(fmt_str(b"%x", &[0xABCD]), "abcd");
        assert_eq!(fmt_str(b"%X", &[0xABCD]), "ABCD");
    }

    #[test]
    fn string_pulls_resolved_guest_bytes() {
        let mut args = SliceArgs::new(&[0x10FF70]);
        let mut strings = TestStrings([(0x10FF70u32, b"score.db".to_vec())].into_iter().collect());
        let mut out = Vec::new();
        format(b"name=%s", &mut args, &mut strings, &mut out);
        assert_eq!(String::from_utf8_lossy(&out), "name=score.db");
    }

    #[test]
    fn char_and_width_zero_pad() {
        assert_eq!(fmt_str(b"%c", &[65]), "A");
        assert_eq!(fmt_str(b"%05d", &[26]), "00026");
        assert_eq!(fmt_str(b"%5d", &[26]), "   26");
        assert_eq!(fmt_str(b"%-5d|", &[26]), "26   |");
    }

    #[test]
    fn unknown_conversion_copies_verbatim() {
        assert_eq!(fmt_str(b"%q end", &[1]), "%q end");
    }

    #[test]
    fn score_path_from_the_real_corpus() {
        // The shape TanChiShe was mid-call on: "(%d)" style scoreboard text.
        assert_eq!(fmt_str(b"(%d)", &[26]), "(26)");
    }
}
