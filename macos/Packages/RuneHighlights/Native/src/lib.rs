//! Versioned C ABI for Rune's native Pierre lexer. No Rust allocation crosses
//! the ownership boundary. The caller lends UTF-8 input for one synchronous call
//! and borrows the result until the same lexer is used again or destroyed.
use rune_highlights::{Highlighter, Lang, Token};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice, str,
};

#[cfg(panic = "abort")]
compile_error!("Rune must be built with panic unwinding to contain lexer failures.");

const MAX_SOURCE: usize = 1 << 20;
const MAX_LANGUAGE: usize = 256;
const ERROR: isize = -1;

pub struct Lexer {
    syntax: Highlighter,
    // Packed triples of UTF-8 start, exclusive end, token table index.
    records: Vec<u32>,
}

#[unsafe(no_mangle)]
pub extern "C" fn lil_rune_v1_create() -> *mut Lexer {
    match catch_unwind(|| {
        Box::into_raw(Box::new(Lexer {
            syntax: Highlighter::new(),
            records: Vec::new(),
        }))
    }) {
        Ok(ptr) => ptr,
        Err(_) => ptr::null_mut(),
    }
}

/// # Safety
/// Pass null or a uniquely owned, live result of lil_rune_v1_create, exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lil_rune_v1_destroy(lexer: *mut Lexer) {
    if !lexer.is_null() {
        // SAFETY: The Swift owner has ended every call and relinquishes the pointer here.
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(lexer) })));
    }
}

/// # Safety
/// length must point to a writable usize. Returned bytes are static UTF-8
/// and stay valid for the lifetime of the loaded library.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lil_rune_v1_name(kind: usize, length: *mut usize) -> *const u8 {
    if length.is_null() || kind >= Token::COUNT {
        return ptr::null();
    }
    let Ok(Some(name)) = catch_unwind(|| Token::all().nth(kind).map(Token::name)) else {
        return ptr::null();
    };
    // SAFETY: The non-null output pointer is valid by contract.
    unsafe { length.write(name.len()) };
    name.as_ptr()
}

impl Lexer {
    fn highlight(&mut self, source: &str, tag: &str) -> Option<isize> {
        self.records.clear();
        let Some(name) = tag.split_ascii_whitespace().next() else {
            return Some(0);
        };
        let lang = Lang::from_name_or_auto(name);
        if lang == Lang::PLAIN || lang == Lang::AUTO {
            return Some(0);
        }
        let (spans, provisional) = self.syntax.highlight_checked(lang, source);
        if provisional || spans.len() > source.len() {
            return None;
        }
        self.records.try_reserve(spans.len() * 3).ok()?;
        let mut previous = 0;
        for (range, token) in spans {
            if range.start < previous
                || range.start >= range.end
                || range.end > source.len()
                || !source.is_char_boundary(range.start)
                || !source.is_char_boundary(range.end)
                || token == Token::NONE
                || token.index() >= Token::COUNT
            {
                return None;
            }
            previous = range.end;
            // All indices are bounded by MAX_SOURCE or Token::COUNT.
            self.records.extend_from_slice(&[
                range.start as u32,
                range.end as u32,
                token.index() as u32,
            ]);
        }
        Some((self.records.len() / 3) as isize)
    }
}

/// # Safety
/// Supply a live, exclusively borrowed lexer and readable, disjoint byte spans
/// for source and language. Output must point to a writable pointer slot. The
/// returned count is in triples, or negative on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lil_rune_v1_highlight(
    lexer: *mut Lexer,
    source: *const u8,
    size: usize,
    language: *const u8,
    language_size: usize,
    output: *mut *const u32,
) -> isize {
    if output.is_null() {
        return ERROR;
    }
    // SAFETY: The Swift caller lends exactly one writable pointer-sized slot.
    unsafe { output.write(ptr::null()) };
    if lexer.is_null() || size > MAX_SOURCE || language_size > MAX_LANGUAGE {
        return ERROR;
    }
    if size == 0 || language_size == 0 {
        return 0;
    }
    if source.is_null() || language.is_null() {
        return ERROR;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Inputs are non-null and their lengths are bounded above.
        // Swift serializes access to this context while both inputs are borrowed.
        let source = str::from_utf8(unsafe { slice::from_raw_parts(source, size) }).ok()?;
        let language =
            str::from_utf8(unsafe { slice::from_raw_parts(language, language_size) }).ok()?;
        let lexer = unsafe { &mut *lexer };
        let count = lexer.highlight(source, language)?;
        if count > 0 {
            // SAFETY: records stays owned by lexer until its next mutable use.
            unsafe { output.write(lexer.records.as_ptr()) };
        }
        Some(count)
    }));
    match result {
        Ok(Some(count)) => count,
        _ => ERROR,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_clear_output_and_leave_the_context_usable() {
        let lexer = lil_rune_v1_create();
        assert!(!lexer.is_null());
        let source = b"let a = 42";
        let tag = b"swift";
        let scan = |text: &[u8], language: &[u8]| {
            let mut output = ptr::dangling::<u32>();
            // SAFETY: Non-overlapping, live buffers and a single test-owned lexer.
            let count = unsafe {
                lil_rune_v1_highlight(
                    lexer,
                    text.as_ptr(),
                    text.len(),
                    language.as_ptr(),
                    language.len(),
                    &mut output,
                )
            };
            assert_eq!(count > 0, !output.is_null());
            count
        };
        let first = scan(source, tag);
        assert!(first > 0);
        assert_eq!(scan(&[0xff], tag), ERROR);
        assert_eq!(scan(source, &[0xff]), ERROR);
        assert_eq!(scan(source, &[b'a'; MAX_LANGUAGE + 1]), ERROR);
        assert_eq!(scan(&vec![b'a'; MAX_SOURCE + 1], tag), ERROR);
        assert_eq!(scan(b"", tag), 0);
        assert_eq!(scan(source, b"unknown-language"), 0);
        assert_eq!(scan(source, tag), first);
        // SAFETY: Sole ownership of this live pointer remains with this test.
        unsafe { lil_rune_v1_destroy(lexer) };
    }
}
