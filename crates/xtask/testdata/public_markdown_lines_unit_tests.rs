#[cfg(test)]
mod tests {
    use super::joins_next;

    /// Known answers, one per rule. Each agrees with pulldown-cmark 0.13.6, which this model was checked against
    /// on 2.47 million generated documents (2026-11-27). The exceptions are the `|` row, kept as a table row as
    /// before, and a tab-indented `>` after a quoted paragraph, where implementations differ (not listed).
    #[test]
    fn joins_follow_commonmark_paragraph_continuation() {
        for (text, joins) in [
            // Only a non-empty ordered item starting at 1, or a non-empty bullet, interrupts a paragraph.
            ("a\n2. b", &[true, false][..]),
            ("a\n10) b", &[true, false]),
            ("a\n1. b", &[false, false]),
            ("a\n1.", &[true, false]),
            ("a\n- b", &[false, false]),
            ("a\n*", &[true, false]),
            // After a list item, any marker at the list's level starts the next item.
            ("1. a\n2. b", &[false, false]),
            ("- a\n\n  b\n2. c", &[false, false, false, false]),
            // Wrapped and lazy lines of list items and block quotes.
            ("- a\n  b", &[true, false]),
            ("- a\nb", &[true, false]),
            ("> a\n> b", &[true, false]),
            ("> a\nb", &[true, false]),
            ("> a\n> > b", &[false, false]),
            ("> a\n- b", &[false, false]),
            // Indented code cannot interrupt a paragraph, and a paragraph cannot continue code.
            ("a\n    b", &[true, false]),
            ("    a\nb", &[false, false]),
            // Headings, setext underlines and fences.
            ("a\n# b", &[false, false]),
            ("a\n#5 b", &[true, false]),
            ("a\n-", &[false, false]),
            ("a\nb\n===\nc", &[true, false, false, false]),
            (
                "a\n```\nb\nc\n```\nd",
                &[false, false, false, false, false, false],
            ),
            ("a\n```x`\nb", &[true, true, false]),
            // An empty item closes at a blank line; a tab counts to the next multiple of 4, in part if need be.
            ("-\n\n    b\nc", &[false, false, false, false]),
            ("* - a\n\t*", &[true, false]),
            // A line holding `|` is a table row.
            ("a\nb | c", &[false, false]),
        ] {
            assert_eq!(joins_next(text), joins, "{text:?}");
        }
    }
}
