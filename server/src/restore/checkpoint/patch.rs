//! Interpret only unified hunk bodies. Ignore patch paths, metadata and
//! optional hunk headings. The checkpoint independently verifies the bytes
//! reconstructed here against the digest from before the turn.
use zeroize::Zeroizing;

fn range(token: &str, sign: char) -> Option<(usize, usize)> {
    let field = token.strip_prefix(sign)?;
    let (start, count) = if let Some((start, count)) = field.split_once(',') {
        (start, count.parse::<usize>().ok()?)
    } else {
        (field, 1)
    };
    // Nonempty ranges use one-based line numbers. An empty range is
    // already the number of lines preceding its insertion point.
    let start = start
        .parse::<usize>()
        .ok()?
        .checked_sub(usize::from(count != 0))?;
    Some((start, count))
}

pub(super) fn reverse(patch: &str, current: &str) -> Option<Zeroizing<String>> {
    let source: Vec<&str> = current.split_inclusive('\n').collect();
    let mut patch = patch.split_inclusive('\n').peekable();
    let mut old = Zeroizing::new(String::new());
    let (mut old_line, mut new_line) = (0usize, 0usize);
    let mut started = false;
    while let Some(line) = patch.next() {
        let Some(header) = line.strip_prefix("@@ ") else {
            if started {
                return None;
            }
            continue;
        };
        let mut fields = header.split_ascii_whitespace();
        let (old_at, old_count) = range(fields.next()?, '-')?;
        let (new_at, new_count) = range(fields.next()?, '+')?;
        if fields.next()? != "@@"
            || old_at.checked_sub(old_line)? != new_at.checked_sub(new_line)?
        {
            return None;
        }
        started = true;
        for unchanged in source.get(new_line..new_at)? {
            old.push_str(unchanged);
        }
        old_line = old_at;
        new_line = new_at;
        let end_old = old_line.checked_add(old_count)?;
        let end_new = new_line.checked_add(new_count)?;
        while old_line < end_old || new_line < end_new {
            let part = patch.next()?;
            let mut content = part.get(1..)?;
            if patch
                .peek()
                .is_some_and(|s| s.trim_end() == "\\ No newline at end of file")
            {
                patch.next()?;
                content = content.strip_suffix('\n')?;
            }
            let op = *part.as_bytes().first()?;
            if !matches!(op, b'+' | b'-' | b' ') {
                return None;
            }
            if op != b'-' {
                if *source.get(new_line)? != content {
                    return None;
                }
                new_line += 1;
            }
            if op != b'+' {
                old.push_str(content);
                old_line += 1;
            }
        }
        if old_line != end_old || new_line != end_new {
            return None;
        }
    }
    for line in source.get(new_line..)? {
        old.push_str(line);
    }
    started.then_some(old)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_incomplete_and_misaligned_hunks() {
        let patch = "@@ -1,2 +1,2 @@\n-a\n+b\n c\n";
        assert_eq!(&**reverse(patch, "b\nc\n").unwrap(), "a\nc\n");
        assert!(reverse(patch, "d\nc\n").is_none());
        assert!(reverse(patch, "b\n").is_none());
        assert!(reverse("@@ -1 +1 @@\n-a\n", "b\n").is_none());
        assert!(reverse("@@ -99 +1 @@\n-a\n+b\n", "b\n").is_none());
        assert!(reverse("@@ -1 +1 @@\n-a\n+b\n+extra\n", "b\n").is_none());
        assert!(reverse("@@ -18446744073709551615 +1 @@\n-a\n+b\n", "b\n").is_none());
    }

    #[test]
    fn validate_mixed_newlines_and_non_contiguous_changes() {
        let patch = "--- a/main\n+++ b/main\n@@ -1 +1,2 @@\n-first\r\n+other\r\n+extra\r\n@@ -3,2 +4 @@\n-end\n-last\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n";
        assert_eq!(
            &**reverse(patch, "other\r\nextra\r\nmiddle\nnew").unwrap(),
            "first\r\nmiddle\nend\nlast"
        );
    }
}
