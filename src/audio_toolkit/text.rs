use natural::phonetics::soundex;
use once_cell::sync::Lazy;
use regex::Regex;
use strsim::osa_distance;

/// Builds an n-gram string by cleaning and concatenating words
///
/// Strips punctuation from each word, lowercases, and joins without spaces.
/// This allows matching "Charge B" against "ChargeBee".
fn build_ngram(words: &[&str]) -> String {
    words
        .iter()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .collect::<Vec<_>>()
        .concat()
}

/// Longest run of transcript words compared against one custom word
/// ("Chat G P T" is four).
const MAX_NGRAM: usize = 4;

/// Words shorter than this are only matched exactly: at two or three letters,
/// one edit turns almost any word into almost any other ("a" -> "AI").
const MIN_FUZZY_CHARS: usize = 4;

/// Words up to this length need to sound alike as well as look alike.
const SHORT_WORD_CHARS: usize = 5;

/// Most of a word that may differ, however alike the two sound. Soundex keeps
/// only three consonants, so on its own it matches unrelated words
/// ("also" / "Alice", "baby" / "Bob").
const MAX_PHONETIC_DISTANCE: f64 = 0.34;

/// How far `candidate` is from `target`: 0.0 is identical, `None` is no match.
/// Both are lowercase without spaces. Lengths are in characters, not bytes, so
/// every script gets the same strictness. `joined` means the candidate is
/// several transcript words glued together, which needs stronger evidence:
/// "a slice" is one edit from "Alice".
fn match_score(candidate: &str, target: &str, joined: bool, threshold: f64) -> Option<f64> {
    if candidate.is_empty() || target.is_empty() {
        return None;
    }
    if candidate == target {
        return Some(0.0);
    }

    let candidate_len = candidate.chars().count();
    let target_len = target.chars().count();
    let shorter = candidate_len.min(target_len);
    let longer = candidate_len.max(target_len);
    if shorter < MIN_FUZZY_CHARS || candidate_len > 50 {
        return None;
    }
    // Recognizers rarely get the first sound wrong, and requiring it keeps
    // rhyming everyday words apart from names.
    if candidate.chars().next() != target.chars().next() {
        return None;
    }
    // Cheap reject: the distance is at least the length difference.
    if (longer - shorter) as f64 > (longer as f64 * 0.25).max(2.0) {
        return None;
    }

    // Counts a swapped pair ("wrold") as one edit.
    let distance = osa_distance(candidate, target) as f64 / longer as f64;

    // Soundex is defined for Latin letters only; for other scripts it reports
    // every word with the same first letter as equal.
    let latin = |word: &str| word.starts_with(|c: char| c.is_ascii_alphabetic()) && word.is_ascii();
    let sounds_alike = latin(candidate) && latin(target) && soundex(candidate, target);

    if sounds_alike {
        let score = distance * 0.3;
        return (distance <= MAX_PHONETIC_DISTANCE && score < threshold).then_some(score);
    }
    if joined || (longer <= SHORT_WORD_CHARS && latin(candidate) && latin(target)) {
        return None;
    }
    (distance < threshold).then_some(distance)
}

/// Applies custom word corrections to transcribed text using fuzzy matching.
///
/// Looks for the best custom word for each run of 1 to [`MAX_NGRAM`] words, so
/// names the recognizer split up are found too ("Charge B" -> "ChargeBee").
///
/// # Arguments
/// * `text` - The input text to correct
/// * `custom_words` - List of custom words to match against
/// * `threshold` - Largest accepted distance (lower = stricter). Exact matches,
///   ignoring case and spaces, are always applied.
pub fn apply_custom_words(text: &str, custom_words: &[String], threshold: f64) -> String {
    // (word as configured, lowercase without spaces)
    let targets: Vec<(&str, String)> = custom_words
        .iter()
        .map(|word| {
            let word = word.trim();
            (word, word.to_lowercase().replace(' ', ""))
        })
        .filter(|(_, key)| !key.is_empty())
        .collect();
    if targets.is_empty() {
        return text.to_string();
    }

    let best_for = |words: &[&str]| -> Option<(&str, f64)> {
        // A name is not split by punctuation: "Charge B, che" is not one word.
        let crosses_punctuation = words.windows(2).any(|pair| {
            !extract_punctuation(pair[0]).1.is_empty() || !extract_punctuation(pair[1]).0.is_empty()
        });
        if crosses_punctuation {
            return None;
        }
        let candidate = build_ngram(words);
        let joined = words.len() > 1;
        targets
            .iter()
            .filter_map(|(word, key)| {
                match_score(&candidate, key, joined, threshold).map(|score| (*word, score))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    };

    let words: Vec<&str> = text.split_whitespace().collect();
    let mut result: Vec<String> = Vec::new();
    let mut i = 0;

    while i < words.len() {
        let longest = MAX_NGRAM.min(words.len() - i);
        // (run length, replacement, score): the lowest score wins. On a tie the
        // longer exact match wins ("MacBook Pro" over "MacBook"), otherwise the
        // shorter one, because the extra word did not help.
        let mut best: Option<(usize, &str, f64)> = None;
        for n in 1..=longest {
            if let Some((word, score)) = best_for(&words[i..i + n]) {
                if best.is_none_or(|(_, _, current)| score < current || score == 0.0) {
                    best = Some((n, word, score));
                }
            }
        }

        // Do not swallow a neighbour: in "a Alice" the pair is close to
        // "Alice", but the second word alone is closer.
        if let Some((n, _, score)) = best {
            let inner_is_better = (1..n)
                .any(|start| best_for(&words[i + start..i + n]).is_some_and(|(_, s)| s < score));
            if inner_is_better {
                best = None;
            }
        }

        match best {
            Some((n, replacement, _)) => {
                let run = &words[i..i + n];
                let (prefix, _) = extract_punctuation(run[0]);
                let (_, suffix) = extract_punctuation(run[n - 1]);
                let corrected = preserve_case_pattern(&run.concat(), replacement);
                result.push(format!("{}{}{}", prefix, corrected, suffix));
                i += n;
            }
            None => {
                result.push(words[i].to_string());
                i += 1;
            }
        }
    }

    result.join(" ")
}

/// Preserves the case pattern of the original word when applying a replacement
fn preserve_case_pattern(original: &str, replacement: &str) -> String {
    let letters: Vec<char> = original.chars().filter(|c| c.is_alphabetic()).collect();
    // A lone capital ("I", "A") says nothing about the word being shouted.
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        replacement.to_uppercase()
    } else if letters.first().is_some_and(|c| c.is_uppercase()) {
        let mut chars = replacement.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        }
    } else {
        replacement.to_string()
    }
}

/// Extracts punctuation prefix and suffix from a word.
///
/// Offsets are kept in bytes (not characters) so slicing stays valid for
/// non-ASCII punctuation: `„Hallo"`, `«bonjour»`, CJK punctuation, etc.
fn extract_punctuation(word: &str) -> (&str, &str) {
    let prefix_end = word
        .char_indices()
        .find(|(_, c)| c.is_alphanumeric())
        .map(|(index, _)| index)
        .unwrap_or(word.len());

    let suffix_start = word
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_alphanumeric())
        .map(|(index, c)| index + c.len_utf8())
        .unwrap_or(0);

    (&word[..prefix_end], &word[suffix_start..])
}

/// Returns filler words appropriate for the given language code.
///
/// Some words like "um" and "ha" are real words in certain languages
/// (e.g., Portuguese "um" = "a/an", Spanish "ha" = "has"), so we only
/// include them as fillers for languages where they are truly fillers.
fn get_filler_words_for_language(lang: &str) -> &'static [&'static str] {
    let base_lang = lang.split(&['-', '_'][..]).next().unwrap_or(lang);

    match base_lang {
        "en" => &[
            "uh", "um", "uhm", "umm", "uhh", "uhhh", "hmm", "hm", "mmm", "mh", "eh", "ehh", "ha",
        ],
        "es" => &["ehm", "mmm", "hmm", "hm"],
        "pt" => &["ahm", "hmm", "mmm", "hm"],
        "fr" => &["euh", "hmm", "hm", "mmm"],
        "de" => &["äh", "ähm", "hmm", "hm", "mmm"],
        "it" => &["ehm", "hmm", "mmm", "hm"],
        "cs" => &["ehm", "hmm", "mmm", "hm"],
        "pl" => &["hmm", "mmm", "hm"],
        "tr" => &["hmm", "mmm", "hm"],
        "ru" => &["хм", "ммм", "hmm", "mmm"],
        "uk" => &["хм", "ммм", "hmm", "mmm"],
        "ar" => &["hmm", "mmm"],
        "ja" => &["hmm", "mmm"],
        "ko" => &["hmm", "mmm"],
        "vi" => &["hmm", "mmm", "hm"],
        "zh" => &["hmm", "mmm"],
        // Conservative universal fallback (no "um", "eh", "ha")
        _ => &[
            "uh", "uhm", "umm", "uhh", "uhhh", "hmm", "hm", "mmm", "mh", "ehh",
        ],
    }
}

static MULTI_SPACE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s{2,}").unwrap());

/// Collapses repeated 1-2 letter words (3+ repetitions) to a single instance.
/// E.g., "wh wh wh wh" -> "wh", "I I I I" -> "I"
fn collapse_stutters(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return text.to_string();
    }

    let mut result: Vec<&str> = Vec::new();
    let mut i = 0;

    while i < words.len() {
        let word = words[i];
        let word_lower = word.to_lowercase();

        // Only process 1-2 letter words
        if word_lower.len() <= 2 && word_lower.chars().all(|c| c.is_alphabetic()) {
            // Count consecutive repetitions (case-insensitive)
            let mut count = 1;
            while i + count < words.len() && words[i + count].to_lowercase() == word_lower {
                count += 1;
            }

            // If 3+ repetitions, collapse to single instance
            if count >= 3 {
                result.push(word);
                i += count;
            } else {
                result.push(word);
                i += 1;
            }
        } else {
            result.push(word);
            i += 1;
        }
    }

    result.join(" ")
}

/// Filters transcription output by removing filler words and stutter artifacts.
///
/// This function cleans up raw transcription text by:
/// 1. Removing filler words based on the app language (or custom list)
/// 2. Collapsing repeated 1-2 letter stutters (e.g., "wh wh wh" -> "wh")
/// 3. Cleaning up excess whitespace
///
/// # Arguments
/// * `text` - The raw transcription text to filter
/// * `lang` - The app language code (e.g., "en", "pt-BR") used to select filler words
/// * `custom_filler_words` - Optional user-provided filler word list. `Some(vec)` overrides
///   language defaults; `Some(empty vec)` disables filtering; `None` uses language defaults.
///
/// # Returns
/// The filtered text with filler words and stutters removed
pub fn filter_transcription_output(
    text: &str,
    lang: &str,
    custom_filler_words: &Option<Vec<String>>,
) -> String {
    let mut filtered = text.to_string();

    // Build filler patterns from custom list or language defaults
    let patterns: Vec<Regex> = match custom_filler_words {
        Some(words) => words
            .iter()
            .filter_map(|word| Regex::new(&format!(r"(?i)\b{}\b[,.]?", regex::escape(word))).ok())
            .collect(),
        None => get_filler_words_for_language(lang)
            .iter()
            .map(|word| Regex::new(&format!(r"(?i)\b{}\b[,.]?", regex::escape(word))).unwrap())
            .collect(),
    };

    // Remove filler words
    for pattern in &patterns {
        filtered = pattern.replace_all(&filtered, "").to_string();
    }

    // Collapse repeated 1-2 letter words (stutter artifacts like "wh wh wh wh")
    filtered = collapse_stutters(&filtered);

    // Clean up multiple spaces to single space
    filtered = MULTI_SPACE_PATTERN.replace_all(&filtered, " ").to_string();

    // Trim leading/trailing whitespace
    filtered.trim().to_string()
}

/// Characters treated as punctuation when matching vocabulary entries.
/// Includes non-ASCII punctuation used by Indic and European scripts so
/// combining marks (which are not alphanumeric) stay part of the word.
fn is_punctuation_char(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(
            c,
            '।' | '॥'
                | '…'
                | '—'
                | '–'
                | '‘'
                | '’'
                | '“'
                | '”'
                | '«'
                | '»'
                | '„'
                | '¿'
                | '¡'
                | '·'
                | '•'
        )
}

/// Splits a word into (leading punctuation, core, trailing punctuation).
fn split_word_punctuation(word: &str) -> (&str, &str, &str) {
    let core = word.trim_matches(is_punctuation_char);
    if core.is_empty() {
        return ("", "", word);
    }
    let start = word.find(core).unwrap_or(0);
    (&word[..start], core, &word[start + core.len()..])
}

fn normalize_word(word: &str) -> String {
    split_word_punctuation(word).1.to_lowercase()
}

/// Applies deterministic whole-word phrase replacements.
///
/// Matching is case-insensitive and only fires on whole words: `cat` will not
/// touch `concatenate`. Longer phrases win, so a multi-word snippet is applied
/// before a shorter word it contains. Replacements are inserted verbatim,
/// line breaks included — useful for names, casing, and canned signature
/// snippets. Punctuation around a matched word is preserved. Run this last:
/// the other filters rejoin words with single spaces.
pub fn apply_replacements<'a, I>(text: &str, replacements: I) -> String
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    // (normalized trigger words, replacement) sorted longest phrase first.
    let mut rules: Vec<(Vec<String>, &str)> = replacements
        .into_iter()
        .filter_map(|(from, to)| {
            let words: Vec<String> = from
                .split_whitespace()
                .map(normalize_word)
                .filter(|w| !w.is_empty())
                .collect();
            if words.is_empty() {
                None
            } else {
                Some((words, to.trim()))
            }
        })
        .collect();

    if rules.is_empty() || text.is_empty() {
        return text.to_string();
    }

    rules.sort_by_key(|rule| std::cmp::Reverse(rule.0.len()));

    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;

    while i < words.len() {
        let mut matched = false;

        for (trigger, to) in &rules {
            let n = trigger.len();
            if i + n > words.len() {
                continue;
            }
            let candidate = &words[i..i + n];
            let is_match = candidate
                .iter()
                .zip(trigger.iter())
                .all(|(word, expected)| normalize_word(word) == *expected);

            if is_match {
                let (prefix, _, _) = split_word_punctuation(candidate[0]);
                let (_, _, suffix) = split_word_punctuation(candidate[n - 1]);
                let replaced = format!("{}{}{}", prefix, to, suffix);
                // An empty replacement deletes the phrase.
                if !replaced.is_empty() {
                    out.push(replaced);
                }
                i += n;
                matched = true;
                break;
            }
        }

        if !matched {
            out.push(words[i].to_string());
            i += 1;
        }
    }

    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_apply_custom_words_exact_match() {
        let text = "hello world";
        let custom_words = vec!["Hello".to_string(), "World".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert_eq!(result, "Hello World");
    }

    #[test]
    fn test_apply_custom_words_fuzzy_match() {
        let text = "helo wrold";
        let custom_words = vec!["hello".to_string(), "world".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert_eq!(result, "hello world");
    }

    #[test]
    fn test_preserve_case_pattern() {
        assert_eq!(preserve_case_pattern("HELLO", "world"), "WORLD");
        assert_eq!(preserve_case_pattern("Hello", "world"), "World");
        assert_eq!(preserve_case_pattern("hello", "WORLD"), "WORLD");
    }

    #[test]
    fn test_extract_punctuation() {
        assert_eq!(extract_punctuation("hello"), ("", ""));
        assert_eq!(extract_punctuation("!hello?"), ("!", "?"));
        assert_eq!(extract_punctuation("...hello..."), ("...", "..."));
    }

    #[test]
    fn test_extract_punctuation_non_ascii() {
        // Multi-byte quotes/punctuation must not panic or split a character.
        assert_eq!(extract_punctuation("„Hallo\""), ("„", "\""));
        assert_eq!(extract_punctuation("«bonjour»"), ("«", "»"));
        assert_eq!(extract_punctuation("。你好！"), ("。", "！"));
        assert_eq!(extract_punctuation("¡hola!"), ("¡", "!"));
        assert_eq!(extract_punctuation("„…"), ("„…", "„…"));
    }

    #[test]
    fn test_empty_custom_words() {
        let text = "hello world";
        let custom_words = vec![];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert_eq!(result, "hello world");
    }

    #[test]
    fn test_filter_filler_words() {
        let text = "So uhm I was thinking uh about this";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "So I was thinking about this");
    }

    #[test]
    fn test_filter_filler_words_case_insensitive() {
        let text = "UHM this is UH a test";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "this is a test");
    }

    #[test]
    fn test_filter_filler_words_with_punctuation() {
        let text = "Well, uhm, I think, uh. that's right";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Well, I think, that's right");
    }

    #[test]
    fn test_filter_cleans_whitespace() {
        let text = "Hello    world   test";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Hello world test");
    }

    #[test]
    fn test_filter_trims() {
        let text = "  Hello world  ";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "Hello world");
    }

    #[test]
    fn test_filter_combined() {
        let text = "  Uhm, so I was, uh, thinking about this  ";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "so I was, thinking about this");
    }

    #[test]
    fn test_filter_preserves_valid_text() {
        let text = "This is a completely normal sentence.";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "This is a completely normal sentence.");
    }

    #[test]
    fn test_filter_stutter_collapse() {
        let text = "w wh wh wh wh wh wh wh wh wh why";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "w wh why");
    }

    #[test]
    fn test_filter_stutter_short_words() {
        let text = "I I I I think so so so so";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "I think so");
    }

    #[test]
    fn test_filter_stutter_mixed_case() {
        let text = "No NO no NO no";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "No");
    }

    #[test]
    fn test_filter_stutter_preserves_two_repetitions() {
        let text = "no no is fine";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "no no is fine");
    }

    #[test]
    fn test_filter_english_removes_um() {
        let text = "um I think um this is good";
        let result = filter_transcription_output(text, "en", &None);
        assert_eq!(result, "I think this is good");
    }

    #[test]
    fn test_filter_portuguese_preserves_um() {
        // "um" means "a/an" in Portuguese
        let text = "um gato bonito";
        let result = filter_transcription_output(text, "pt", &None);
        assert_eq!(result, "um gato bonito");
    }

    #[test]
    fn test_filter_spanish_preserves_ha() {
        // "ha" means "has" in Spanish
        let text = "ha sido un buen día";
        let result = filter_transcription_output(text, "es", &None);
        assert_eq!(result, "ha sido un buen día");
    }

    #[test]
    fn test_filter_language_code_with_region() {
        // "pt-BR" should normalize to "pt"
        let text = "um gato bonito";
        let result = filter_transcription_output(text, "pt-BR", &None);
        assert_eq!(result, "um gato bonito");
    }

    #[test]
    fn test_filter_custom_filler_words_override() {
        let custom = Some(vec!["okay".to_string(), "right".to_string()]);
        let text = "okay so I think right this works";
        let result = filter_transcription_output(text, "en", &custom);
        assert_eq!(result, "so I think this works");
    }

    #[test]
    fn test_filter_custom_filler_words_empty_disables() {
        let custom = Some(vec![]);
        let text = "So uhm I was thinking uh about this";
        let result = filter_transcription_output(text, "en", &custom);
        // No filler words removed since custom list is empty
        assert_eq!(result, "So uhm I was thinking uh about this");
    }

    #[test]
    fn test_filter_unknown_language_uses_fallback() {
        let text = "uh I think uhm this works";
        let result = filter_transcription_output(text, "xx", &None);
        assert_eq!(result, "I think this works");
    }

    #[test]
    fn test_filter_fallback_does_not_remove_um() {
        // Fallback (unknown language) should not remove "um" since it's a real word in some languages
        let text = "um I think this works";
        let result = filter_transcription_output(text, "xx", &None);
        assert_eq!(result, "um I think this works");
    }

    #[test]
    fn test_apply_custom_words_ngram_two_words() {
        let text = "il cui nome è Charge B, che permette";
        let custom_words = vec!["ChargeBee".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert!(result.contains("ChargeBee,"));
        assert!(!result.contains("Charge B"));
    }

    #[test]
    fn test_apply_custom_words_ngram_three_words() {
        let text = "use Chat G P T for this";
        let custom_words = vec!["ChatGPT".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert!(result.contains("ChatGPT"));
    }

    #[test]
    fn test_apply_custom_words_prefers_longer_ngram() {
        let text = "Open AI GPT model";
        let custom_words = vec!["OpenAI".to_string(), "GPT".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert_eq!(result, "OpenAI GPT model");
    }

    #[test]
    fn test_apply_custom_words_ngram_preserves_case() {
        let text = "CHARGE B is great";
        let custom_words = vec!["ChargeBee".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert!(result.contains("CHARGEBEE"));
    }

    #[test]
    fn test_apply_custom_words_ngram_with_spaces_in_custom() {
        // Custom word with space should also match against split words
        let text = "using Mac Book Pro";
        let custom_words = vec!["MacBook Pro".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        assert!(result.contains("MacBook"));
    }

    #[test]
    fn test_apply_custom_words_trailing_number_not_doubled() {
        // Verify that trailing non-alpha chars (like numbers) aren't double-counted
        // between build_ngram stripping them and extract_punctuation capturing them
        let text = "use GPT4 for this";
        let custom_words = vec!["GPT-4".to_string()];
        let result = apply_custom_words(text, &custom_words, 0.5);
        // Should NOT produce "GPT-44" (double-counting the trailing 4)
        assert!(
            !result.contains("GPT-44"),
            "got double-counted result: {}",
            result
        );
    }

    #[test]
    fn test_replacements_are_case_insensitive_whole_words() {
        let rules = [("github", "GitHub")];
        assert_eq!(
            apply_replacements("push to github, not concatenate", rules),
            "push to GitHub, not concatenate"
        );
        assert_eq!(
            apply_replacements("GITHUB is great", rules),
            "GitHub is great"
        );
    }

    #[test]
    fn test_replacements_longest_phrase_wins() {
        let rules = [
            ("signature", "sig"),
            ("my signature", "Best regards, Arbind"),
        ];
        assert_eq!(
            apply_replacements("add my signature here", rules),
            "add Best regards, Arbind here"
        );
    }

    #[test]
    fn test_replacements_snippet_with_punctuation() {
        let rules = [("address here", "42 MG Road, Bengaluru")];
        assert_eq!(
            apply_replacements("my address here, thanks", rules),
            "my 42 MG Road, Bengaluru, thanks"
        );
    }

    #[test]
    fn test_replacements_indic_and_combining_marks() {
        let rules = [("वीकीपर", "Voicr")];
        assert_eq!(apply_replacements("वीकीपर अच्छा है", rules), "Voicr अच्छा है");
    }

    #[test]
    fn test_replacements_adjacent_occurrences() {
        let rules = [("x", "y")];
        assert_eq!(apply_replacements("x x x", rules), "y y y");
    }

    #[test]
    fn test_replacements_empty_rules_leave_text_alone() {
        assert_eq!(
            apply_replacements("hello world", std::iter::empty::<(&str, &str)>()),
            "hello world"
        );
    }

    #[test]
    fn test_replacements_do_not_touch_substrings() {
        let rules = [("cat", "dog")];
        assert_eq!(
            apply_replacements("concatenate the cat", rules),
            "concatenate the dog"
        );
    }

    #[test]
    fn custom_words_keep_common_words() {
        // Defaults from the README. Each of these used to be rewritten.
        let unchanged = |text: &str, words: &[&str]| {
            let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
            assert_eq!(apply_custom_words(text, &words, 0.3), text);
        };
        unchanged("I also saw a baby and a bee", &["Alice", "Bob"]);
        unchanged("this is a good idea and I like it", &["AI"]);
        unchanged("मैं काम करता हूँ और किताब कागज कमरा", &["कविता"]);
        unchanged("a slice of pizza else also", &["Alice"]);
        unchanged("nothing to match", &["", "  "]);
    }

    #[test]
    fn custom_words_still_fix_near_misses() {
        let fix = |text: &str, words: &[&str]| {
            let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
            apply_custom_words(text, &words, 0.3)
        };
        assert_eq!(
            fix("ask alice and bob.", &["Alice", "Bob"]),
            "ask Alice and Bob."
        );
        assert_eq!(fix("open voicer now", &["Voicr"]), "open Voicr now");
        assert_eq!(
            fix("the parakeat model", &["Parakeet"]),
            "the Parakeet model"
        );
        assert_eq!(fix("we use a i daily", &["AI"]), "we use AI daily");
        assert_eq!(fix("यह कवित है", &["कविता"]), "यह कविता है");
    }

    #[test]
    fn custom_words_do_not_swallow_neighbours() {
        let words = vec!["Voicr".to_string(), "Alice".to_string()];
        assert_eq!(
            apply_custom_words("voicr is great", &words, 0.3),
            "Voicr is great"
        );
        assert_eq!(
            apply_custom_words("saw a alice", &words, 0.3),
            "saw a Alice"
        );
    }

    #[test]
    fn custom_words_join_spelled_out_names() {
        let words = vec!["ChatGPT".to_string()];
        assert_eq!(
            apply_custom_words("use Chat G P T for this", &words, 0.3),
            "use ChatGPT for this"
        );
    }

    #[test]
    fn replacements_are_verbatim() {
        let rules = [
            ("my signature", "Best regards,\n\nArbind"),
            ("scratch that", ""),
        ];
        assert_eq!(
            apply_replacements("add my signature", rules),
            "add Best regards,\n\nArbind"
        );
        assert_eq!(apply_replacements("one scratch that two", rules), "one two");
    }
}
