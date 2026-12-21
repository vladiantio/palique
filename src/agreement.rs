//! LocalAgreement-2 for streaming dictation.
//!
//! Interims commit the longest word prefix shared by two consecutive partial
//! hypotheses; `is_final` results commit the rest of the utterance. Committed
//! words are never retracted (the controller cannot delete cursor text).

#[derive(Debug, Default, PartialEq, Eq)]
pub struct AgreementUpdate {
    /// New text ready to be delivered. It already includes any leading space
    /// needed to join the previous committed text.
    pub commit: Option<String>,
    /// Hypothesis tail not yet committed (shown in the HUD).
    pub pending: String,
}

#[derive(Debug, Default)]
pub struct Agreement {
    /// Words of the current utterance already committed.
    segment_committed: Vec<String>,
    /// Previous partial hypothesis of the current utterance.
    prev_words: Option<Vec<String>>,
    /// Everything committed so far in the whole stream.
    total_text: String,
}

impl Agreement {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn total_text(&self) -> &str {
        &self.total_text
    }

    pub fn is_empty(&self) -> bool {
        self.total_text.is_empty()
    }

    /// Processes an interim hypothesis. The first interim never commits.
    pub fn interim(&mut self, text: &str) -> AgreementUpdate {
        let words = split_words(text);
        let lcp = match &self.prev_words {
            Some(prev) => common_prefix_len(prev, &words),
            None => 0,
        };
        self.prev_words = Some(words.clone());

        let committed = self.segment_committed.len();
        let commit = if lcp > committed {
            let new_words = words[committed..lcp].to_vec();
            self.segment_committed.extend(new_words.iter().cloned());
            self.emit_new_words(&new_words)
        } else {
            None
        };

        let pending = if words.starts_with(&self.segment_committed) {
            words[self.segment_committed.len()..].join(" ")
        } else {
            words.join(" ")
        };
        AgreementUpdate { commit, pending }
    }

    /// Processes a final hypothesis, commits the remaining text and resets the
    /// utterance state for the next endpoint.
    pub fn final_result(&mut self, text: &str) -> AgreementUpdate {
        let words = split_words(text);
        let commit = self.commit_final(&words);
        self.segment_committed.clear();
        self.prev_words = None;
        AgreementUpdate {
            commit,
            pending: String::new(),
        }
    }

    fn commit_final(&mut self, words: &[String]) -> Option<String> {
        let committed = &self.segment_committed;
        if committed.is_empty() {
            return self.emit_new_words(words);
        }
        if words.starts_with(committed) {
            return self.emit_new_words(&words[committed.len()..]);
        }
        // The final hypothesis may add punctuation to the last committed word
        // (e.g. "mundo" -> "mundo."). Extend it in place without retracting.
        let n = committed.len();
        if words.len() >= n
            && words[..n - 1] == committed[..n - 1]
            && words[n - 1].starts_with(&committed[n - 1])
        {
            let suffix = &words[n - 1][committed[n - 1].len()..];
            let rest = &words[n..];
            if suffix.is_empty() && rest.is_empty() {
                return None;
            }
            let mut piece = String::from(suffix);
            self.total_text.push_str(suffix);
            if !rest.is_empty() {
                let joined = rest.join(" ");
                if !self.total_text.ends_with(char::is_whitespace) {
                    piece.push(' ');
                    self.total_text.push(' ');
                }
                piece.push_str(&joined);
                self.total_text.push_str(&joined);
            }
            return Some(piece);
        }
        // Diverged inside the committed prefix: never retract; append any extra
        // words the final has beyond the committed count.
        if words.len() > committed.len() {
            self.emit_new_words(&words[committed.len()..])
        } else {
            None
        }
    }

    fn emit_new_words(&mut self, words: &[String]) -> Option<String> {
        if words.is_empty() {
            return None;
        }
        let joined = words.join(" ");
        let piece = if self.total_text.is_empty() || self.total_text.ends_with(char::is_whitespace)
        {
            joined
        } else {
            format!(" {joined}")
        };
        self.total_text.push_str(&piece);
        Some(piece)
    }
}

fn split_words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

fn common_prefix_len(a: &[String], b: &[String]) -> usize {
    a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commits_only_after_two_matching_partials() {
        let mut a = Agreement::new();
        let u = a.interim("hola");
        assert_eq!(u.commit, None);
        assert_eq!(u.pending, "hola");
        assert_eq!(a.total_text(), "");

        let u = a.interim("hola mundo");
        assert_eq!(u.commit.as_deref(), Some("hola"));
        assert_eq!(u.pending, "mundo");

        let u = a.interim("hola mundo");
        assert_eq!(u.commit.as_deref(), Some(" mundo"));
        assert_eq!(u.pending, "");

        let u = a.final_result("hola mundo");
        assert_eq!(u.commit, None);
        assert_eq!(u.pending, "");
        assert_eq!(a.total_text(), "hola mundo");
    }

    #[test]
    fn final_extends_last_committed_word_with_punctuation() {
        let mut a = Agreement::new();
        a.interim("hola");
        a.interim("hola mundo");
        a.interim("hola mundo");
        assert_eq!(a.total_text(), "hola mundo");
        let u = a.final_result("hola mundo.");
        assert_eq!(u.commit.as_deref(), Some("."));
        assert_eq!(a.total_text(), "hola mundo.");
    }

    #[test]
    fn final_commits_remaining_words_and_resets_between_utterances() {
        let mut a = Agreement::new();
        a.interim("hola");
        a.interim("hola mundo");
        assert_eq!(a.total_text(), "hola");
        let u = a.final_result("hola mundo");
        assert_eq!(u.commit.as_deref(), Some(" mundo"));
        assert_eq!(a.total_text(), "hola mundo");

        let u = a.interim("adios");
        assert_eq!(u.commit, None);
        assert_eq!(u.pending, "adios");
        let u = a.final_result("adios amigo");
        assert_eq!(u.commit.as_deref(), Some(" adios amigo"));
        assert_eq!(a.total_text(), "hola mundo adios amigo");
    }

    #[test]
    fn final_without_interims_commits_everything() {
        let mut a = Agreement::new();
        let u = a.final_result("una frase completa");
        assert_eq!(u.commit.as_deref(), Some("una frase completa"));
        assert_eq!(a.total_text(), "una frase completa");
    }

    #[test]
    fn empty_final_does_not_commit_or_break_next_segment() {
        let mut a = Agreement::new();
        let u = a.final_result("   ");
        assert_eq!(u.commit, None);
        assert_eq!(a.total_text(), "");
        let u = a.final_result("siguiente");
        assert_eq!(u.commit.as_deref(), Some("siguiente"));
        assert_eq!(a.total_text(), "siguiente");
    }

    #[test]
    fn divergence_never_retracts_committed_text() {
        let mut a = Agreement::new();
        a.interim("hola");
        a.interim("hola mundo");
        a.interim("hola mundo");
        let u = a.final_result("hola mundo cruel");
        assert_eq!(u.commit.as_deref(), Some(" cruel"));
        assert_eq!(a.total_text(), "hola mundo cruel");

        // If the final has fewer words than committed, nothing new is emitted.
        let mut b = Agreement::new();
        b.interim("uno");
        b.interim("uno dos");
        b.interim("uno dos");
        let u = b.final_result("uno");
        assert_eq!(u.commit, None);
        assert_eq!(b.total_text(), "uno dos");
    }
}
