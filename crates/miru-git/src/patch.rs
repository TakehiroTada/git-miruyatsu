//! Single-file unified patches and partial patches for line staging.
//!
//! To stage some lines of a change, we rewrite the file's unstaged patch so
//! it contains only those lines and apply it to the index. Unselected lines
//! are neutralised the way `git add -p` does: an unselected deletion becomes
//! context, an unselected addition disappears. For the reverse direction
//! (unstaging, or discarding working-tree changes) the roles swap.

use std::{borrow::Cow, ops::RangeInclusive};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
    /// `\ No newline at end of file`, attached to the line before it.
    NoNewline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchLine {
    pub kind: LineKind,
    /// Line number in the old file (context and removed lines).
    pub old: Option<usize>,
    /// Line number in the new file (context and added lines).
    pub new: Option<usize>,
    /// The raw patch line, prefix included, without the trailing newline.
    pub raw: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: usize,
    pub new_start: usize,
    /// Text after the second `@@`, e.g. a function name.
    pub section: String,
    /// Indices into [`FilePatch::lines`].
    pub lines: std::ops::Range<usize>,
}

/// One file's patch, as printed by `git diff` for a single path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilePatch {
    /// `diff --git`, `index`, mode lines, `---` and `+++`.
    pub header: Vec<String>,
    pub hunks: Vec<Hunk>,
    pub lines: Vec<PatchLine>,
}

/// Which side a line number refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

/// Direction a partial patch will be applied in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyDirection {
    /// `git apply` (e.g. staging unstaged lines).
    Forward,
    /// `git apply -R` (unstaging staged lines, discarding unstaged lines).
    Reverse,
}

impl FilePatch {
    /// Parses the patch of one file. Returns `None` if there is no hunk
    /// (binary files, pure mode changes) since those can't be split.
    pub fn parse(patch: &str) -> Option<Self> {
        let mut result = FilePatch::default();
        let mut old = 0;
        let mut new = 0;
        let mut in_hunks = false;
        for raw in patch.lines() {
            if let Some(rest) = raw.strip_prefix("@@ ") {
                let (ranges, section) = rest.split_once(" @@").unwrap_or((rest, ""));
                let mut parts = ranges.split(' ');
                let old_start = parse_start(parts.next()?.strip_prefix('-')?)?;
                let new_start = parse_start(parts.next()?.strip_prefix('+')?)?;
                old = old_start;
                new = new_start;
                let start = result.lines.len();
                result.hunks.push(Hunk {
                    old_start,
                    new_start,
                    section: section.trim().to_owned(),
                    lines: start..start,
                });
                in_hunks = true;
                continue;
            }
            if !in_hunks {
                if raw.starts_with("diff --git") && !result.header.is_empty() {
                    // A second file: only single-file patches are supported.
                    return None;
                }
                result.header.push(raw.to_owned());
                continue;
            }
            let (kind, old_no, new_no) = match raw.as_bytes().first() {
                Some(b' ') | None => {
                    let line = (LineKind::Context, Some(old), Some(new));
                    old += 1;
                    new += 1;
                    line
                }
                Some(b'-') => {
                    let line = (LineKind::Removed, Some(old), None);
                    old += 1;
                    line
                }
                Some(b'+') => {
                    let line = (LineKind::Added, None, Some(new));
                    new += 1;
                    line
                }
                Some(b'\\') => (LineKind::NoNewline, None, None),
                _ => return None,
            };
            result.lines.push(PatchLine {
                kind,
                old: old_no,
                new: new_no,
                raw: raw.to_owned(),
            });
            if let Some(hunk) = result.hunks.last_mut() {
                hunk.lines.end = result.lines.len();
            }
        }
        (!result.hunks.is_empty()).then_some(result)
    }

    /// The index of the patch line showing `line` on `side`.
    pub fn line_index(&self, side: Side, line: usize) -> Option<usize> {
        self.lines.iter().position(|patch_line| match side {
            Side::Old => patch_line.old == Some(line),
            Side::New => patch_line.new == Some(line),
        })
    }

    /// Patch line indices between two positions, inclusive, in either order.
    pub fn range_between(
        &self,
        (start_side, start): (Side, usize),
        (end_side, end): (Side, usize),
    ) -> Option<RangeInclusive<usize>> {
        let a = self.line_index(start_side, start)?;
        let b = self.line_index(end_side, end)?;
        Some(a.min(b)..=a.max(b))
    }

    /// The hunk containing patch line `ix`.
    pub fn hunk_at(&self, ix: usize) -> Option<&Hunk> {
        self.hunks.iter().find(|hunk| hunk.lines.contains(&ix))
    }

    /// Builds a patch containing only the changed lines for which
    /// `selected(index)` is true. Returns `None` if nothing changes.
    pub fn partial(
        &self,
        direction: ApplyDirection,
        selected: impl Fn(usize) -> bool,
    ) -> Option<String> {
        let mut out = String::new();
        for line in &self.header {
            out.push_str(line);
            out.push('\n');
        }
        let mut any = false;
        // Old-side lines dropped from (or added to) earlier hunks shift the
        // new-side start of later ones.
        let mut shift: isize = 0;
        for hunk in &self.hunks {
            let mut body: Vec<Cow<str>> = Vec::new();
            let mut old_count = 0;
            let mut new_count = 0;
            let mut changed = false;
            let mut last_kept = false;
            for ix in hunk.lines.clone() {
                let line = &self.lines[ix];
                let text = &line.raw;
                let content = text.get(1..).unwrap_or("");
                let keep_as = match (line.kind, selected(ix), direction) {
                    (LineKind::Context, _, _) => Some(' '),
                    (LineKind::NoNewline, _, _) => {
                        if last_kept {
                            body.push(Cow::Borrowed(text));
                        }
                        continue;
                    }
                    (LineKind::Added, true, _) | (LineKind::Removed, true, _) => {
                        changed = true;
                        Some(text.as_bytes()[0] as char)
                    }
                    // Unselected: keep what the target already has.
                    (LineKind::Removed, false, ApplyDirection::Forward) => Some(' '),
                    (LineKind::Added, false, ApplyDirection::Forward) => None,
                    (LineKind::Added, false, ApplyDirection::Reverse) => Some(' '),
                    (LineKind::Removed, false, ApplyDirection::Reverse) => None,
                };
                last_kept = keep_as.is_some();
                match keep_as {
                    Some(' ') => {
                        old_count += 1;
                        new_count += 1;
                        if line.kind == LineKind::Context {
                            body.push(Cow::Borrowed(text));
                        } else {
                            body.push(Cow::Owned(format!(" {content}")));
                        }
                    }
                    Some('-') => {
                        old_count += 1;
                        body.push(Cow::Borrowed(text));
                    }
                    Some('+') => {
                        new_count += 1;
                        body.push(Cow::Borrowed(text));
                    }
                    _ => {}
                }
            }
            if !changed {
                continue;
            }
            any = true;
            let new_start = (hunk.old_start as isize + shift).max(0) as usize;
            let new_start = if new_count == 0 {
                new_start.saturating_sub(1)
            } else {
                new_start.max(1)
            };
            shift += new_count as isize - old_count as isize;
            out.push_str(&format!(
                "@@ -{},{} +{},{} @@\n",
                hunk.old_start, old_count, new_start, new_count
            ));
            for line in body {
                out.push_str(&line);
                out.push('\n');
            }
        }
        any.then_some(out)
    }
}

fn parse_start(range: &str) -> Option<usize> {
    range.split(',').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "\
diff --git a/f.txt b/f.txt
index 1111111..2222222 100644
--- a/f.txt
+++ b/f.txt
@@ -1,4 +1,4 @@
 one
-two
-three
+TWO
+THREE
 four
@@ -10,2 +10,3 @@ fn tail
 ten
+ten and a half
 eleven
";

    #[test]
    fn parses_hunks_and_line_numbers() {
        let patch = FilePatch::parse(PATCH).unwrap();
        assert_eq!(patch.header.len(), 4);
        assert_eq!(patch.hunks.len(), 2);
        assert_eq!(patch.hunks[1].section, "fn tail");
        assert_eq!(patch.line_index(Side::Old, 2), Some(1));
        assert_eq!(patch.line_index(Side::New, 3), Some(4));
        assert_eq!(patch.line_index(Side::New, 11), Some(7));
        assert_eq!(patch.hunk_at(8).unwrap().old_start, 10);
    }

    #[test]
    fn stages_selected_lines_only() {
        let patch = FilePatch::parse(PATCH).unwrap();
        // Select "-two" and "+TWO".
        let partial = patch
            .partial(ApplyDirection::Forward, |ix| ix == 1 || ix == 3)
            .unwrap();
        assert!(partial.contains("@@ -1,4 +1,4 @@\n one\n-two\n three\n+TWO\n four\n"));
        assert!(!partial.contains("ten and a half"), "{partial}");
    }

    #[test]
    fn reverse_keeps_unselected_additions_as_context() {
        let patch = FilePatch::parse(PATCH).unwrap();
        let partial = patch
            .partial(ApplyDirection::Reverse, |ix| ix == 3)
            .unwrap();
        assert!(
            partial.contains("@@ -1,3 +1,4 @@\n one\n+TWO\n THREE\n four\n"),
            "{partial}"
        );
    }

    #[test]
    fn nothing_selected_is_none() {
        let patch = FilePatch::parse(PATCH).unwrap();
        assert!(patch.partial(ApplyDirection::Forward, |_| false).is_none());
    }

    #[test]
    fn binary_patches_have_no_hunks() {
        let binary = "diff --git a/x.png b/x.png\nindex 1..2 100644\nBinary files a/x.png and b/x.png differ\n";
        assert!(FilePatch::parse(binary).is_none());
    }
}
