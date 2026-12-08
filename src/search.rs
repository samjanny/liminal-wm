//! Launcher search: case-insensitive matching and ranking of application names.
//! Pure logic, no Win32. The candidate list is small (hundreds of entries), so
//! a linear scan per keystroke costs microseconds: no index is kept.

/// Score of `name_lc` (already lowercase) for one lowercase query token;
/// `None` = no match. Higher is better.
fn token_score(token: &str, name_lc: &str) -> Option<i32> {
    if token.is_empty() {
        return Some(0);
    }
    if name_lc == token {
        return Some(1000);
    }
    if name_lc.starts_with(token) {
        return Some(800);
    }
    // Start of a word ("code" matches "Visual Studio Code").
    let mut best: Option<i32> = None;
    for (i, _) in name_lc.match_indices(token) {
        let at_word_start = name_lc[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let s = if at_word_start { 600 } else { 400 - (i as i32).min(100) };
        best = Some(best.map_or(s, |b: i32| b.max(s)));
    }
    if best.is_some() {
        return best;
    }
    // Initials ("vsc" matches "Visual Studio Code").
    let initials: String = name_lc
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(|w| w.chars().next())
        .collect();
    if initials.starts_with(token) && token.chars().count() >= 2 {
        return Some(500);
    }
    // Ordered subsequence ("ntpd" matches "notepad"), penalised by gaps.
    let mut gaps = 0i32;
    let mut chars = name_lc.chars();
    for q in token.chars() {
        let mut skipped = 0;
        loop {
            match chars.next() {
                Some(c) if c == q => break,
                Some(_) => skipped += 1,
                None => return None,
            }
        }
        gaps += skipped;
    }
    Some((200 - gaps * 5).max(10))
}

/// Score for a whole (possibly multi-word) query: every token must match.
pub fn score(query_lc: &str, name_lc: &str) -> Option<i32> {
    let mut total = 0;
    let mut any = false;
    for tok in query_lc.split_whitespace() {
        total += token_score(tok, name_lc)?;
        any = true;
    }
    if !any {
        return Some(0);
    }
    Some(total)
}

/// Returns indices into `names_lc` of matching entries, best first.
/// Ties: shorter name first, then alphabetical (stable, deterministic).
pub fn rank(query: &str, names_lc: &[String]) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut hits: Vec<(i32, usize)> = names_lc
        .iter()
        .enumerate()
        .filter_map(|(i, n)| score(&q, n).map(|s| (s, i)))
        .collect();
    hits.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| names_lc[a.1].chars().count().cmp(&names_lc[b.1].chars().count()))
            .then_with(|| names_lc[a.1].cmp(&names_lc[b.1]))
    });
    hits.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_lowercase()).collect()
    }

    #[test]
    fn prefix_beats_substring_beats_fuzzy() {
        let n = names(&["Notepad++", "Notepad", "Windows Notepad Helper", "Note-taking pad", "Network Tool"]);
        let r = rank("notepad", &n);
        assert_eq!(n[r[0]], "notepad");
        assert_eq!(n[r[1]], "notepad++");
        assert_eq!(n[r[2]], "windows notepad helper");
        assert_eq!(n[r[3]], "note-taking pad"); // ordered subsequence
        assert_eq!(r.len(), 4); // "network tool" does not match
    }

    #[test]
    fn word_start_and_initials() {
        let n = names(&["Visual Studio Code", "Codec Tool", "Xcodex"]);
        let r = rank("code", &n);
        assert_eq!(n[r[0]], "codec tool"); // prefix
        assert_eq!(n[r[1]], "visual studio code"); // word start
        assert_eq!(n[r[2]], "xcodex"); // inner substring
        let r = rank("vsc", &n);
        assert_eq!(n[r[0]], "visual studio code");
    }

    #[test]
    fn multi_word_requires_all_tokens() {
        let n = names(&["Windows PowerShell", "PowerShell 7", "Windows Terminal"]);
        let r = rank("win power", &n);
        assert_eq!(r.len(), 1);
        assert_eq!(n[r[0]], "windows powershell");
    }

    #[test]
    fn empty_query_lists_everything_sorted() {
        let n = names(&["b", "a", "cc"]);
        let r = rank("  ", &n);
        assert_eq!(r.iter().map(|&i| n[i].as_str()).collect::<Vec<_>>(), ["a", "b", "cc"]);
    }

    #[test]
    fn unicode_case_insensitive() {
        let n = names(&["Città Mappe", "Ärger"]);
        assert_eq!(rank("CITTÀ", &n).len(), 1);
        assert_eq!(n[rank("är", &n)[0]], "ärger");
    }

    #[test]
    fn no_match() {
        let n = names(&["Calculator"]);
        assert!(rank("zz", &n).is_empty());
    }
}
