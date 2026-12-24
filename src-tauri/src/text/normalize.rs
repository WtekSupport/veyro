use crate::text::corrections::apply_corrections;
use crate::text::dictionary::Dictionary;

/// Placeholder tokens from Sherpa/Vosk BPE vocab that must not appear in user text.
pub fn strip_stt_special_tokens(text: &str) -> String {
    let mut result = text.to_string();
    while let Some(start) = result.find("<redacted") {
        let Some(rel_end) = result[start..].find('>') else {
            break;
        };
        let end = start + rel_end + 1;
        result.replace_range(start..end, " ");
    }
    for token in [
        "<unk>",
        "<UNK>",
        "[unk]",
        "[UNK]",
        "[CLS]",
        "[SEP]",
        "[PAD]",
        "[MASK]",
        "<s>",
        "</s>",
        "<blank>",
        "<sil>",
        "▁", // sentencepiece-style space marker sometimes leaked
    ] {
        result = result.replace(token, " ");
    }
    // Clean leaked BERT/WordPiece continuation markers (e.g. from Silero TE):
    // standalone `##.` / `##,` / `##` and word-leading `##token`.
    let cleaned_tokens: Vec<String> = result
        .split_whitespace()
        .filter_map(|word| {
            if let Some(rest) = word.strip_prefix("##") {
                let trimmed =
                    rest.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'));
                if trimmed.is_empty() {
                    None
                } else {
                    Some(rest.to_string())
                }
            } else {
                Some(word.to_string())
            }
        })
        .collect();
    cleaned_tokens.join(" ")
}

/// Lightweight text cleanup without LLM involvement.
///
/// Remove known Whisper artifacts before any text-processing mode runs.
pub fn clean_raw_transcription(text: &str) -> String {
    let text = strip_stt_special_tokens(text.trim());
    let text = strip_whisper_hallucinations(&text);
    if is_whisper_hallucination_only(&text) || is_whisper_prompt_echo(&text) {
        return String::new();
    }
    text.split("\n\n")
        .map(collapse_speech_stutters)
        .map(|block| cleanup_chunk_punctuation_and_stutters(&block))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Clean chunk-boundary punctuation glitches and obvious partial-word stutters
/// without removing intentional mid-sentence/trailing pause ellipses (`...`).
pub fn cleanup_chunk_punctuation_and_stutters(text: &str) -> String {
    let mut s = text.trim().to_string();
    // 1. Strip leading ellipsis/dots at paragraph start (`... Слово` -> `Слово`).
    while let Some(rest) = s
        .strip_prefix("...")
        .or_else(|| s.strip_prefix(".."))
        .or_else(|| s.strip_prefix('…'))
    {
        s = rest.trim_start().to_string();
    }
    // 2. Collapse double punctuation across chunk seams (`. ...` -> `.`).
    while s.contains(". ...") {
        s = s.replace(". ...", ".");
    }
    while s.contains(". …") {
        s = s.replace(". …", ".");
    }
    // 3. Collapse stray double dots `..` (not `...`) into a single period `.`.
    let chars: Vec<char> = s.chars().collect();
    let mut normalized = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '.' {
            let start = i;
            while i < chars.len() && chars[i] == '.' {
                i += 1;
            }
            let count = i - start;
            if count == 2 {
                normalized.push('.');
            } else {
                for _ in 0..count {
                    normalized.push('.');
                }
            }
        } else if chars[i] == '«'
            && i > 0
            && chars[i - 1].is_alphanumeric()
        {
            normalized.push(' ');
            normalized.push('«');
            i += 1;
        } else {
            normalized.push(chars[i]);
            i += 1;
        }
    }
    // 4. Collapse partial-word stutters:
    //    - `<word> <word without 1st char>` (e.g. `сотрудники отрудники` -> `сотрудники`)
    //    - `<non-preposition 1-letter> <word starting with it>` (e.g. `П профессий` -> `профессий`)
    let words: Vec<&str> = normalized.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut idx = 0;
    while idx < words.len() {
        if idx + 1 < words.len() {
            let cur = words[idx];
            let next = words[idx + 1];
            let cur_clean = cur.trim_matches(|c: char| !c.is_alphabetic());
            let next_clean = next.trim_matches(|c: char| !c.is_alphabetic());
            let cur_chars: Vec<char> = cur_clean.chars().collect();
            let next_chars: Vec<char> = next_clean.chars().collect();

            let is_non_preposition_single_letter = cur_chars.len() == 1
                && next_chars.len() >= 3
                && cur_chars[0].to_lowercase().eq(next_chars[0].to_lowercase())
                && !matches!(
                    cur_chars[0].to_lowercase().next(),
                    Some('в' | 'с' | 'к' | 'о' | 'у' | 'и' | 'а' | 'я' | 'a' | 'i')
                );

            if is_non_preposition_single_letter {
                idx += 1;
                continue;
            }

            if cur_chars.len() >= 4 && next_chars.len() == cur_chars.len() - 1 {
                let tail_matches = cur_chars[1..]
                    .iter()
                    .zip(next_chars.iter())
                    .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()));
                if tail_matches {
                    let trailing_punct: String = next
                        .chars()
                        .rev()
                        .take_while(|c| !c.is_alphanumeric())
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                    if !trailing_punct.is_empty() && !cur.ends_with(&trailing_punct) {
                        out.push(format!("{cur}{trailing_punct}"));
                    } else {
                        out.push(cur.to_string());
                    }
                    idx += 2;
                    continue;
                }
            }
        }
        out.push(words[idx].to_string());
        idx += 1;
    }
    // 5. Capitalize the first letter of a word following a single sentence-ending period
    //    (e.g. `4 700. теперь` -> `4 700. Теперь`), leaving `...` and abbreviations alone.
    for i in 1..out.len() {
        let prev = out[i - 1].as_str();
        let prev_is_sentence_dot = prev.ends_with('.')
            && !prev.ends_with("..")
            && prev.trim_end_matches('.').chars().count() >= 2;
        if prev_is_sentence_dot {
            let mut chars = out[i].chars();
            if let Some(first) = chars.next() {
                if first.is_lowercase() {
                    out[i] = format!("{}{}", first.to_uppercase(), chars.as_str());
                }
            }
        }
    }
    out.join(" ")
}

/// Drop transcriptions that mostly repeat the Whisper `initial_prompt` (common on silence).
pub fn strip_prompt_echo(text: &str, prompt: Option<&str>) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }

    if is_whisper_prompt_echo(text) {
        return String::new();
    }

    let Some(prompt) = prompt.map(str::trim).filter(|value| !value.is_empty()) else {
        return text.to_string();
    };

    let text_norm = alphanumeric_lower(text);
    let prompt_norm = alphanumeric_lower(prompt);
    if !text_norm.is_empty() && prompt_norm.contains(&text_norm) && is_likely_prompt_echo(text) {
        return String::new();
    }

    if transcription_words_match_prompt(text, prompt) && is_likely_prompt_echo(text) {
        return String::new();
    }

    text.to_string()
}

pub fn clean_raw_transcription_with_dictionary(text: &str, dictionary: &Dictionary) -> String {
    let text = clean_raw_transcription(text);
    apply_corrections(&text, &dictionary.corrections)
}

/// Collapse false restarts from speech-to-text, e.g.
/// "под каждую собиралась под каждую систему" -> "под каждую систему".
pub fn collapse_speech_stutters(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 2 {
        return text.to_string();
    }

    const MAX_PHRASE_WORDS: usize = 5;
    const MAX_GAP_WORDS: usize = 3;

    let mut result = Vec::new();
    let mut index = 0usize;
    let mut collapsed = false;

    while index < words.len() {
        let mut skipped = false;

        'scan: for phrase_len in (1..=MAX_PHRASE_WORDS.min(words.len() - index)).rev() {
            if index + phrase_len >= words.len() {
                continue;
            }

            let phrase = &words[index..index + phrase_len];
            // A lone word is a stutter only when repeated back to back ("мы мы"); with a gap it is
            // usually just a common word used twice ("под каждую … под каждый").
            let max_gap = if phrase_len == 1 { 0 } else { MAX_GAP_WORDS };
            let search_end = (index + phrase_len + max_gap).min(words.len().saturating_sub(phrase_len));

            for repeat_at in (index + phrase_len)..=search_end {
                if repeat_at + phrase_len <= words.len() && words[repeat_at..repeat_at + phrase_len] == *phrase
                {
                    index = repeat_at;
                    skipped = true;
                    break 'scan;
                }
            }
        }

        if skipped {
            collapsed = true;
            continue;
        }

        result.push(words[index]);
        index += 1;
    }

    if !collapsed {
        // Nothing to collapse: keep the caller's spacing (Original mode relies on it).
        return text.to_string();
    }
    result.join(" ")
}

pub fn apply_original(text: &str) -> String {
    text.trim().to_string()
}

/// Maximum sentences per auto-generated paragraph in Basic cleanup mode.
const BASIC_MAX_PARAGRAPH_SENTENCES: usize = 2;
/// Soft character limit per paragraph before forcing a break at the next sentence.
const BASIC_MAX_PARAGRAPH_CHARS: usize = 220;
/// Optimization (AI) mode: slightly longer blocks, plus semantic marker breaks.
const OPTIMIZATION_MAX_PARAGRAPH_SENTENCES: usize = 3;
const OPTIMIZATION_MAX_PARAGRAPH_CHARS: usize = 340;

pub fn apply_basic_cleanup(text: &str) -> String {
    let mut text = clean_raw_transcription(text);
    if text.is_empty() {
        return text;
    }

    text = collapse_whitespace(&text);
    text = crate::text::basic_cleanup::apply_basic_speech_cleanup(&text);
    text = ensure_spaces_after_punctuation(&text);
    text = crate::text::basic_cleanup::collapse_orphan_dot_artifacts(&text);
    text = text
        .split("\n\n")
        .map(crate::text::basic_cleanup::dedupe_consecutive_sentences)
        .filter(|block| !block.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    text = crate::text::basic_cleanup::collapse_orphan_dot_artifacts(&text);
    text = wrap_into_readable_paragraphs(&text);
    text = capitalize_paragraphs(&text);
    text = crate::text::basic_cleanup::fix_spurious_mid_sentence_capitals(&text);
    ensure_trailing_space_after_terminal_punctuation(&text)
}

/// Split long dictation blocks into shorter paragraphs for readability.
pub fn wrap_into_readable_paragraphs(text: &str) -> String {
    wrap_paragraphs_with_limits(
        text,
        BASIC_MAX_PARAGRAPH_SENTENCES,
        BASIC_MAX_PARAGRAPH_CHARS,
        false,
    )
}

/// Layout for Optimization (AI) rewrite output: semantic breaks + readable paragraph width.
pub fn apply_optimization_paragraphs(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let normalized = normalize_optimization_line_breaks(trimmed);
    let wrapped = wrap_paragraphs_with_limits(
        &normalized,
        OPTIMIZATION_MAX_PARAGRAPH_SENTENCES,
        OPTIMIZATION_MAX_PARAGRAPH_CHARS,
        true,
    );
    capitalize_paragraphs(&wrapped)
}

fn wrap_paragraphs_with_limits(
    text: &str,
    max_sentences: usize,
    max_chars: usize,
    semantic_markers: bool,
) -> String {
    if text.is_empty() {
        return String::new();
    }

    text.split("\n\n")
        .map(|block| split_block_into_paragraphs(block, max_sentences, max_chars, semantic_markers))
        .filter(|block| !block.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn split_block_into_paragraphs(
    block: &str,
    max_sentences: usize,
    max_chars: usize,
    semantic_markers: bool,
) -> String {
    let block = block.trim_start();
    if block.trim().is_empty() {
        return String::new();
    }

    let trailing = trailing_whitespace(block);
    let content = block.trim_end();

    let sentences = split_sentences(content);
    if sentences.len() <= max_sentences && content.chars().count() <= max_chars {
        return format!("{content}{trailing}");
    }

    let groups = if semantic_markers {
        group_sentences_on_semantic_markers(sentences)
    } else {
        vec![sentences]
    };

    let mut paragraphs = Vec::new();
    for group in groups {
        paragraphs.extend(paragraphs_from_sentence_group(
            group,
            max_sentences,
            max_chars,
        ));
    }

    let mut result = paragraphs.join("\n\n");
    result.push_str(&trailing);
    result
}

fn paragraphs_from_sentence_group(
    sentences: Vec<String>,
    max_sentences: usize,
    max_chars: usize,
) -> Vec<String> {
    if sentences.is_empty() {
        return Vec::new();
    }

    if sentences.len() <= max_sentences {
        let joined = join_sentences(&sentences);
        if joined.chars().count() <= max_chars {
            return vec![joined];
        }
    }

    let mut paragraphs = Vec::new();
    let mut current = Vec::new();
    let mut current_chars = 0usize;

    for sentence in sentences {
        let sentence_chars = sentence.chars().count();
        let needs_break = !current.is_empty()
            && (current.len() >= max_sentences
                || current_chars.saturating_add(sentence_chars) > max_chars);
        if needs_break {
            paragraphs.push(join_sentences(&current));
            current.clear();
            current_chars = 0;
        }
        current_chars = current_chars.saturating_add(sentence_chars);
        if !current.is_empty() {
            current_chars += 1;
        }
        current.push(sentence);
    }

    if !current.is_empty() {
        paragraphs.push(join_sentences(&current));
    }

    paragraphs
}

fn group_sentences_on_semantic_markers(sentences: Vec<String>) -> Vec<Vec<String>> {
    const MARKERS: &[&str] = &[
        "во-первых",
        "во-вторых",
        "во-третьих",
        "во-четвертых",
        "во-пятых",
        "первое",
        "второе",
        "третье",
        "четвертое",
        "четвёртое",
        "пятое",
        "наконец",
        "итак",
        "в заключение",
        "first",
        "second",
        "third",
        "finally",
        "in conclusion",
    ];

    let mut groups: Vec<Vec<String>> = Vec::new();
    for sentence in sentences {
        let lower = sentence.trim_start().to_lowercase();
        let starts_marker = MARKERS
            .iter()
            .any(|marker| lower.starts_with(marker));
        if starts_marker && groups.last().is_some_and(|g| !g.is_empty()) {
            groups.push(Vec::new());
        }
        if groups.is_empty() {
            groups.push(Vec::new());
        }
        groups.last_mut().expect("group").push(sentence);
    }

    groups
}

fn normalize_optimization_line_breaks(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0usize;

    while index < chars.len() {
        if chars[index] != '\n' {
            out.push(chars[index]);
            index += 1;
            continue;
        }

        let mut end = index;
        while end < chars.len() && chars[end] == '\n' {
            end += 1;
        }
        let newline_run = end - index;

        if newline_run >= 2 {
            if !out.ends_with("\n\n") {
                out.push_str("\n\n");
            }
        } else {
            let after = chars.get(end).copied();
            let sentence_break = out
                .trim_end()
                .ends_with(['.', '!', '?', '…', ':']);
            let next_starts_thought = after.is_some_and(|ch| {
                ch.is_uppercase() || ch == '«' || ch == '"' || ch == '('
            });
            if sentence_break && next_starts_thought {
                if !out.ends_with("\n\n") {
                    out.push_str("\n\n");
                }
            } else if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
        }

        index = end;
    }

    while out.ends_with('\n') {
        out.pop();
    }
    out
}

fn trailing_whitespace(text: &str) -> String {
    text.chars()
        .rev()
        .take_while(|ch| ch.is_whitespace())
        .collect::<String>()
        .chars()
        .rev()
        .collect()
}

pub(crate) fn join_sentences(sentences: &[String]) -> String {
    sentences.join(" ")
}

pub(crate) fn sentence_word_jaccard(left: &str, right: &str) -> f64 {
    word_jaccard(left, right)
}

pub(crate) fn split_sentences(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }

    let mut sentences = Vec::new();
    let mut start = 0usize;

    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if !matches!(ch, '.' | '!' | '?' | '…') {
            index += 1;
            continue;
        }

        if ch == '.' && is_decimal_point(&chars, index) {
            index += 1;
            continue;
        }

        // Treat `...` / `….` as one terminator (do not split on the first dot).
        let mut end_punct = index + 1;
        if ch == '.' {
            while end_punct < chars.len() && chars[end_punct] == '.' {
                end_punct += 1;
            }
        } else if ch == '…' {
            while end_punct < chars.len() && matches!(chars[end_punct], '…' | '.') {
                end_punct += 1;
            }
        }

        let mut end = end_punct;
        while end < chars.len() && chars[end].is_whitespace() {
            end += 1;
        }

        let sentence: String = chars[start..end_punct].iter().collect();
        if !sentence.trim().is_empty() {
            sentences.push(sentence.trim().to_string());
        }
        start = end;
        index = end;
    }

    if start < chars.len() {
        let tail: String = chars[start..].iter().collect();
        if !tail.trim().is_empty() {
            sentences.push(tail.trim().to_string());
        }
    }

    if sentences.is_empty() {
        sentences.push(text.trim().to_string());
    }

    sentences
}

pub fn apply_spoken_punctuation(text: &str, lang: &str) -> String {
    crate::text::spoken_punctuation::apply_spoken_punctuation(text, lang)
}

/// Backward-compatible wrapper for tests.
pub fn normalize_transcription(
    raw: &str,
    cleanup_enabled: bool,
    spoken_punctuation: bool,
) -> String {
    let mut text = if cleanup_enabled {
        apply_basic_cleanup(raw)
    } else {
        let mut text = clean_raw_transcription(raw);
        text = ensure_spaces_after_punctuation(&text);
        ensure_trailing_space_after_terminal_punctuation(&text)
    };

    if spoken_punctuation {
        text = apply_spoken_punctuation(&text, "ru");
    }

    text
}

/// Whisper often hallucinates TV subtitle credits on silence or low audio.
pub fn strip_whisper_hallucinations(text: &str) -> String {
    const MARKERS: &[&str] = &[
        "Редактор субтитров",
        "Субтитры создал",
        "Субтитры создавал",
        "Субтитры сделал",
        "субтитры создавал",
        "субтитры сделал",
        "DimaTorzok",
        "dimatorzok",
        ". Корректор",
        "Корректор:",
        "Subtitles by",
        "Translated by",
        "Amara.org",
        "Thanks for watching",
        "Thank you for watching",
        "Please subscribe",
        "Продолжение следует",
        "Не забудьте подписаться",
        "Подписывается интересный канал",
        "интересный канал в интернете",
        "Подписывайтесь на канал",
        "Спасибо за просмотр",
        "Благодарю за просмотр",
        "Смотрите продолжение",
        "Субтитры:",
        "MBC",
        "www.",
    ];

    let lower = text.to_lowercase();
    let mut cut_at = text.len();
    for marker in MARKERS {
        if let Some(index) = lower.find(&marker.to_lowercase()) {
            cut_at = cut_at.min(index);
        }
    }

    text.get(..cut_at).unwrap_or(text).trim_end().to_string()
}

fn is_whisper_prompt_echo(text: &str) -> bool {
    let lower = text.to_lowercase();
    let trimmed = lower.trim().trim_end_matches('.').trim();

    if trimmed == "термины" || trimmed == "terms" {
        return true;
    }

    let ends_empty_terms = trimmed.ends_with("термины") || trimmed.ends_with("terms");
    let has_lang_prefix = lower.contains("русская")
        && (lower.contains("диктов") || lower.contains("диектов"))
        || lower.contains("english dictation");

    if ends_empty_terms && has_lang_prefix {
        return true;
    }

    if let Some(index) = lower.rfind("термины") {
        let after = lower[index + "термины".len()..]
            .trim()
            .trim_start_matches(':')
            .trim()
            .trim_end_matches('.');
        if after.is_empty() {
            let before = lower[..index].trim().trim_end_matches('.');
            if before.is_empty() || has_lang_prefix || before.contains("диктов") {
                return true;
            }
        }
    }

    false
}

/// Short utterances that repeat the initial prompt are usually silence hallucinations.
fn is_likely_prompt_echo(text: &str) -> bool {
    text.chars().count() <= 40 || text.split_whitespace().count() <= 4
}

fn transcription_words_match_prompt(text: &str, prompt: &str) -> bool {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|word| word.trim_matches(|ch: char| !ch.is_alphanumeric()).to_lowercase())
        .filter(|word| !word.is_empty())
        .collect();

    if words.is_empty() {
        return false;
    }

    let prompt_words: Vec<String> = prompt
        .split_whitespace()
        .map(|word| word.trim_matches(|ch: char| !ch.is_alphanumeric()).to_lowercase())
        .filter(|word| !word.is_empty())
        .collect();

    if prompt_words.is_empty() {
        return false;
    }

    words
        .iter()
        .all(|word| prompt_word_matches(word, &prompt_words))
}

fn prompt_word_matches(word: &str, prompt_words: &[String]) -> bool {
    prompt_words.iter().any(|candidate| {
        if word == candidate {
            return true;
        }
        word.len() >= 6 && candidate.len() >= 6 && words_within_one_edit(word, candidate)
    })
}

fn words_within_one_edit(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }

    let (shorter, longer) = if left.len() <= right.len() {
        (left, right)
    } else {
        (right, left)
    };

    if longer.len() - shorter.len() > 1 {
        return false;
    }

    let mut edits = 0usize;
    let mut short_index = 0usize;
    let mut long_index = 0usize;
    let short_chars: Vec<char> = shorter.chars().collect();
    let long_chars: Vec<char> = longer.chars().collect();

    while short_index < short_chars.len() && long_index < long_chars.len() {
        if short_chars[short_index] == long_chars[long_index] {
            short_index += 1;
            long_index += 1;
            continue;
        }

        edits += 1;
        if edits > 1 {
            return false;
        }

        if short_chars.len() == long_chars.len() {
            short_index += 1;
            long_index += 1;
        } else {
            long_index += 1;
        }
    }

    edits + (long_chars.len() - long_index) + (short_chars.len() - short_index) <= 1
}

/// Whisper/Sherpa often emit YouTube-style subtitle credits mentioning DimaTorzok.
fn is_dimatorzok_subtitle_hallucination(normalized: &str) -> bool {
    if !normalized.contains("dimatorzok") {
        return false;
    }
    normalized.contains("субтитр")
        || normalized.len() <= 48
        || KNOWN_DIMATORZOK_ONLY
            .iter()
            .any(|pattern| normalized == *pattern)
}

const KNOWN_DIMATORZOK_ONLY: &[&str] = &[
    "субтитрысоздавалdimatorzok",
    "субтитрысделалdimatorzok",
    "субтитрысоздалdimatorzok",
    "субтитрысоздалdimatorzokov",
    "dimatorzok",
    "dimatorzokov",
];

/// Whisper/Sherpa often label non-speech audio (music, applause) with short English tags.
pub fn is_music_or_media_label_only(text: &str) -> bool {
    let normalized = alphanumeric_lower(text);
    if normalized.is_empty() {
        return false;
    }

    const MEDIA_ONLY: &[&str] = &[
        "music",
        "musics",
        "backgroundmusic",
        "instrumental",
        "instrumentals",
        "applause",
        "laughter",
        "silence",
        "quiet",
        "noise",
        "static",
        "musicplaying",
        "bgm",
        "музыка",
        "музыкальнаякомпозиция",
        "композиция",
        "аплодисменты",
        "смех",
        "тишина",
    ];

    if MEDIA_ONLY.iter().any(|pattern| normalized == *pattern) {
        return true;
    }

    let stripped = text
        .trim()
        .trim_matches(['[', ']', '(', ')', '♪', '♫', '…', '.'])
        .trim()
        .to_lowercase();
    let stripped_norm = alphanumeric_lower(&stripped);
    MEDIA_ONLY.iter().any(|pattern| stripped_norm == *pattern)
}

fn is_whisper_hallucination_only(text: &str) -> bool {
    let normalized = alphanumeric_lower(text);
    if normalized.is_empty() {
        return true;
    }

    if is_whisper_prompt_echo(text) {
        return true;
    }

    if is_dimatorzok_subtitle_hallucination(&normalized) {
        return true;
    }

    if is_music_or_media_label_only(text) {
        return true;
    }

    const KNOWN_ONLY: &[&str] = &[
        "редакторсубтитровасинецкаякорректораегорова",
        "редакторсубтитровасинецкаякорректоракуликова",
        "субтитрысоздалdimatorzokov",
        "субтитрысоздавалdimatorzok",
        "субтитрысделалdimatorzok",
        "субтитрысоздалdimatorzok",
        "dimatorzok",
        "dimatorzokov",
        "subtitlesby",
        "translatedby",
        "amaradotorg",
        "thanksforwatching",
        "thankyouforwatching",
        "pleasesubscribe",
        "продолжениеследует",
        "незабудьтеподписаться",
        "подписываетсяинтересныйканалвинтернете",
        "подписываетсяинтересныйканал",
        "интересныйканалвинтернете",
        "спасибозапросмотр",
        "благодарюзапросмотр",
        "подписывайтесьнаканал",
        "смотритепродолжение",
    ];

    KNOWN_ONLY.iter().any(|pattern| normalized == *pattern)
}

fn alphanumeric_lower(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

fn word_jaccard(left: &str, right: &str) -> f64 {
    use std::collections::HashSet;

    let left: HashSet<_> = left
        .split_whitespace()
        .filter(|token| token.chars().any(|ch| ch.is_alphanumeric()))
        .map(str::to_lowercase)
        .collect();
    let right: HashSet<_> = right
        .split_whitespace()
        .filter(|token| token.chars().any(|ch| ch.is_alphanumeric()))
        .map(str::to_lowercase)
        .collect();
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let intersection = left.intersection(&right).count();
    let union = left.union(&right).count();
    intersection as f64 / union as f64
}

/// When VAD splits overlap, the session buffer can contain the same passage twice in a row.
pub fn dedupe_ptt_session_overlap(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() < 20 {
        return trimmed.to_string();
    }

    let mid = words.len() / 2;
    let first = words[..mid].join(" ");
    let second = words[mid..].join(" ");
    if word_jaccard(&first, &second) >= 0.82 {
        return first;
    }

    trimmed.to_string()
}

/// Drop consecutive sentences or paragraphs that repeat the same content (common LLM/STT failure).
pub fn dedupe_near_duplicate_passages(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let paragraphs: Vec<&str> = trimmed
        .split("\n\n")
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();

    if paragraphs.len() > 1 {
        let mut kept: Vec<String> = Vec::new();
        for part in paragraphs {
            if kept
                .last()
                .is_some_and(|prev| word_jaccard(prev, part) >= 0.88)
            {
                continue;
            }
            kept.push(part.to_string());
        }
        return ensure_spaces_after_punctuation(&kept.join("\n\n"));
    }

    let sentences: Vec<&str> = trimmed
        .split_inclusive('.')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if sentences.len() < 2 {
        return trimmed.to_string();
    }

    let mut kept: Vec<String> = Vec::new();
    for part in sentences {
        if kept
            .last()
            .is_some_and(|prev| word_jaccard(prev, part) >= 0.9)
        {
            continue;
        }
        kept.push(part.to_string());
    }
    ensure_spaces_after_punctuation(&kept.join(" "))
}

/// Adds a trailing space so the next injected dictation block does not glue on.
pub fn ensure_trailing_block_separator(text: &str) -> String {
    if text.is_empty() || text.ends_with(char::is_whitespace) {
        return text.to_string();
    }

    let mut result = text.to_string();
    result.push(' ');
    result
}

/// Trailing space after terminal punctuation only (injection glue without touching plain phrases).
pub fn ensure_trailing_space_after_terminal_punctuation(text: &str) -> String {
    if text.is_empty() || text.ends_with(char::is_whitespace) {
        return text.to_string();
    }
    let Some(last) = text.chars().last() else {
        return text.to_string();
    };
    if matches!(last, '.' | '!' | '?' | '…') {
        let mut result = text.to_string();
        result.push(' ');
        result
    } else {
        text.to_string()
    }
}

pub fn ensure_spaces_after_punctuation(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut result = String::with_capacity(text.len() + 4);

    for (index, ch) in chars.iter().copied().enumerate() {
        result.push(ch);
        if should_add_space_after(&chars, index) {
            result.push(' ');
        }
    }

    result
}

fn should_add_space_after(chars: &[char], index: usize) -> bool {
    let ch = chars[index];
    let Some(next) = chars.get(index + 1).copied() else {
        return false;
    };

    if next.is_whitespace() {
        return false;
    }

    match ch {
        '.' => {
            !is_decimal_point(chars, index)
                && !is_filename_extension_dot(chars, index)
                && should_separate_from_next(next)
        }
        ':' => !is_time_colon(chars, index) && !is_protocol_colon(chars, index) && should_separate_from_next(next),
        ',' | '!' | '?' | ';' | '…' | '—' | '–' | '»' | ')' | ']' | '‚' | '“' => {
            should_separate_from_next(next)
        }
        _ => false,
    }
}

fn should_separate_from_next(next: char) -> bool {
    next.is_alphanumeric() || matches!(next, '«' | '(' | '"' | '„' | '—' | '–')
}

fn is_protocol_colon(chars: &[char], index: usize) -> bool {
    if chars[index] != ':' {
        return false;
    }
    let before: String = chars[..index].iter().collect();
    before.ends_with("http") || before.ends_with("https") || before.ends_with("ftp")
}

fn is_filename_extension_dot(chars: &[char], index: usize) -> bool {
    if chars[index] != '.' {
        return false;
    }
    let ext: String = chars[index + 1..]
        .iter()
        .take_while(|ch| ch.is_ascii_alphabetic())
        .collect();
    if !(2..=5).contains(&ext.len()) || !ext.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    chars[..index]
        .iter()
        .rev()
        .take_while(|ch| ch.is_ascii_alphanumeric() || **ch == '_')
        .count()
        >= 1
}

fn is_decimal_point(chars: &[char], index: usize) -> bool {
    chars[index] == '.'
        && chars
            .get(index.wrapping_sub(1))
            .is_some_and(|ch| ch.is_ascii_digit())
        && chars.get(index + 1).is_some_and(|ch| ch.is_ascii_digit())
}

fn is_time_colon(chars: &[char], index: usize) -> bool {
    chars[index] == ':'
        && chars
            .get(index.wrapping_sub(1))
            .is_some_and(|ch| ch.is_ascii_digit())
        && chars.get(index + 1).is_some_and(|ch| ch.is_ascii_digit())
}

fn collapse_whitespace(text: &str) -> String {
    text.split("\n\n")
        .map(|block| block.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|block| !block.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn capitalize_paragraphs(text: &str) -> String {
    text.split("\n\n")
        .map(|paragraph| capitalize_first_letter(paragraph.trim_start()))
        .filter(|paragraph| !paragraph.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn capitalize_first_letter(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_stt_special_tokens_removes_unk_and_wordpiece_markers() {
        assert_eq!(
            strip_stt_special_tokens("просто в [UNK] вы пишем"),
            "просто в вы пишем"
        );
        assert_eq!(
            strip_stt_special_tokens("по желанию. ##. можно самому написать"),
            "по желанию. можно самому написать"
        );
        assert_eq!(
            strip_stt_special_tokens("бренд lo. ##. etrinity"),
            "бренд lo. etrinity"
        );
        assert_eq!(strip_stt_special_tokens("foo ##bar #tag"), "foo bar #tag");
    }

    #[test]
    fn cleanup_chunk_punctuation_and_stutters_fixes_real_samples() {
        assert_eq!(
            cleanup_chunk_punctuation_and_stutters("... Влияет на это климат."),
            "Влияет на это климат."
        );
        assert_eq!(
            cleanup_chunk_punctuation_and_stutters("поручил. ... Разбирать почту."),
            "поручил. Разбирать почту."
        );
        assert_eq!(
            cleanup_chunk_punctuation_and_stutters("Агент делает.."),
            "Агент делает."
        );
        assert_eq!(
            cleanup_chunk_punctuation_and_stutters("по списку... П профессий."),
            "по списку... профессий."
        );
        assert_eq!(
            cleanup_chunk_punctuation_and_stutters("идут сотрудники отрудники, которые"),
            "идут сотрудники, которые"
        );
        // Preserve valid single-letter Russian prepositions & intentional `...`.
        assert_eq!(
            cleanup_chunk_punctuation_and_stutters("в выборе с собой..."),
            "в выборе с собой..."
        );
        assert_eq!(
            cleanup_chunk_punctuation_and_stutters("написана«полная занятость»"),
            "написана «полная занятость»"
        );
        assert_eq!(
            cleanup_chunk_punctuation_and_stutters("до 20 000. и тут. 4 700. теперь."),
            "до 20 000. И тут. 4 700. Теперь."
        );
    }

    #[test]
    fn spoken_punctuation_is_replaced() {
        let text = normalize_transcription("привет запятая как дела вопросительный знак", false, true);
        assert_eq!(text, "привет, как дела?");
    }

    #[test]
    fn cleanup_collapses_whitespace_and_capitalizes() {
        let text = normalize_transcription("  hello   world  ", true, false);
        assert_eq!(text, "Hello world");
    }

    #[test]
    fn strips_vosk_redacted_placeholders() {
        let raw = "он ответил [UNK] «скучно» и у [UNK] «гори в аду!»";
        assert_eq!(
            clean_raw_transcription(raw),
            "он ответил «скучно» и у «гори в аду!»"
        );
    }

    #[test]
    fn strips_whisper_subtitle_hallucination() {
        let raw = "привет мир Редактор субтитров А.Синецкая Корректор А.Егорова";
        let text = normalize_transcription(raw, false, false);
        assert_eq!(text, "привет мир");
    }

    #[test]
    fn drops_subtitle_hallucination_only() {
        let raw = "Редактор субтитров: А. Синецкая. Корректор: А. Егорова.";
        assert!(clean_raw_transcription(raw).is_empty());
    }

    #[test]
    fn strips_subtitle_hallucination_case_insensitive() {
        let raw = "hello редактор субтитров: test";
        assert_eq!(clean_raw_transcription(raw), "hello");
    }

    #[test]
    fn strips_dimatorzok_subtitle_variants() {
        assert!(clean_raw_transcription("Субтитры создавал DimaTorzok").is_empty());
        assert!(clean_raw_transcription("субтитры сделал DimaTorzok").is_empty());
        assert_eq!(
            clean_raw_transcription("Привет мир субтитры сделал DimaTorzok"),
            "Привет мир"
        );
    }

    #[test]
    fn detects_music_label_only() {
        assert!(is_music_or_media_label_only("[Music]"));
        assert!(is_music_or_media_label_only("(music)"));
        assert!(is_music_or_media_label_only("Music"));
        assert!(clean_raw_transcription("[Music]").is_empty());
        assert!(!is_music_or_media_label_only("Hello music lovers"));
    }

    #[test]
    fn strips_youtube_channel_subscribe_hallucination() {
        let raw = "Реальный текст. Подписывается интересный канал в интернете.";
        assert_eq!(clean_raw_transcription(raw), "Реальный текст.");
        assert!(clean_raw_transcription("Подписывается интересный канал в интернете.").is_empty());
    }

    #[test]
    fn adds_space_after_punctuation() {
        let text = normalize_transcription("привет,как дела?", false, false);
        assert_eq!(text, "привет, как дела? ");
    }

    #[test]
    fn adds_space_after_period_before_cyrillic_word() {
        assert_eq!(
            ensure_spaces_after_punctuation("апокалипсисом.Второе,третье"),
            "апокалипсисом. Второе, третье"
        );
    }

    #[test]
    fn adds_trailing_space_after_terminal_period() {
        assert_eq!(
            ensure_trailing_space_after_terminal_punctuation(&ensure_spaces_after_punctuation(
                "Первое предложение."
            )),
            "Первое предложение. "
        );
    }

    #[test]
    fn basic_cleanup_keeps_trailing_space_after_period() {
        assert_eq!(
            apply_basic_cleanup("первое предложение."),
            "Первое предложение. "
        );
    }

    #[test]
    fn basic_cleanup_capitalizes_after_period_and_softens_incomplete() {
        let raw =
            "Это слушай, я даже не знаю. предложить. ну короче говоря. давай съездим сегодня. город.";
        let out = apply_basic_cleanup(raw);
        assert!(out.contains("не знаю..."), "out: {out}");
        assert!(out.contains("Предложить..."), "out: {out}");
        assert!(out.contains("короче говоря..."), "out: {out}");
        assert!(out.contains("Давай съездим сегодня."), "out: {out}");
        assert!(out.contains("Город..."), "out: {out}");
    }

    #[test]
    fn basic_cleanup_dedupes_repeated_sentence() {
        let raw = "Видно как. Видно как. Дальше текст.";
        let out = apply_basic_cleanup(raw);
        assert_eq!(out.matches("Видно как.").count(), 1, "out: {out}");
        assert!(out.contains("Дальше"), "out: {out}");
    }

    #[test]
    fn dedupe_ptt_session_overlap_removes_near_duplicate_halves() {
        let first = "люди интересные неупакованные не банально мыслящие какой ужас был во всем мире";
        let duplicated = format!("{first} {first}");
        let deduped = dedupe_ptt_session_overlap(&duplicated);
        assert_eq!(deduped, first);
    }

    #[test]
    fn trailing_block_separator_adds_space_without_punctuation() {
        assert_eq!(
            ensure_trailing_block_separator("первый блок"),
            "первый блок "
        );
    }

    #[test]
    fn trailing_block_separator_keeps_existing_whitespace() {
        assert_eq!(ensure_trailing_block_separator("уже есть "), "уже есть ");
    }

    #[test]
    fn keeps_decimal_and_time_without_extra_spaces() {
        let text = normalize_transcription("версия 3.14 в 12:30", false, false);
        assert_eq!(text, "версия 3.14 в 12:30");
    }

    #[test]
    fn original_mode_skips_cleanup() {
        let text = apply_original("  hello   world  ");
        assert_eq!(text, "hello   world");
    }

    #[test]
    fn basic_cleanup_without_spoken_punctuation() {
        let text = apply_basic_cleanup("  hello   world  ");
        assert_eq!(text, "Hello world");
    }

    #[test]
    fn basic_cleanup_splits_long_text_into_paragraphs() {
        let raw = "Первый блок текста короткий. Второй блок уже подлиннее. \
            Третий блок продолжает мысль. Четвёртый блок завершает фразу.";
        let text = apply_basic_cleanup(raw);
        assert!(text.contains("\n\n"), "expected paragraphs, got: {text:?}");
        assert!(!text.starts_with("\n\n"));
    }

    #[test]
    fn wrap_into_readable_paragraphs_splits_by_sentence_count() {
        let text = wrap_into_readable_paragraphs("One. Two. Three. Four.");
        assert_eq!(text, "One. Two.\n\nThree. Four.");
    }

    #[test]
    fn basic_cleanup_keeps_short_text_as_single_paragraph() {
        let text = apply_basic_cleanup("Короткая фраза. И ещё одна.");
        assert!(!text.contains('\n'));
    }

    #[test]
    fn basic_cleanup_preserves_existing_paragraph_breaks() {
        let text = apply_basic_cleanup("Первый абзац.\n\nВторой абзац.");
        assert_eq!(text.matches("\n\n").count(), 1);
    }

    #[test]
    fn optimization_paragraphs_split_long_prose() {
        let raw = "Первое предложение длинное. Второе продолжает мысль. \
            Третье развивает тему. Четвёртое подводит итог. Пятое завершает блок.";
        let text = apply_optimization_paragraphs(raw);
        assert!(
            text.contains("\n\n"),
            "expected paragraph breaks, got: {text:?}"
        );
    }

    #[test]
    fn optimization_paragraphs_break_on_first_second_third() {
        let raw = "Вступление без маркера. Первое, нужно сделать раз. \
            Второе, нужно сделать два. Третье, нужно сделать три.";
        let text = apply_optimization_paragraphs(raw);
        assert!(text.matches("\n\n").count() >= 2, "got: {text:?}");
    }

    #[test]
    fn optimization_normalizes_single_newline_between_sentences() {
        let raw = "Первый абзац закончен.\nВторой начинается здесь.";
        let text = apply_optimization_paragraphs(raw);
        assert_eq!(text, "Первый абзац закончен.\n\nВторой начинается здесь.");
    }

    #[test]
    fn split_sentences_keeps_decimal_points() {
        let sentences = split_sentences("версия 3.14 стабильна. релиз завтра.");
        assert_eq!(sentences.len(), 2);
        assert!(sentences[0].contains("3.14"));
    }

    #[test]
    fn split_sentences_keeps_ellipsis_as_single_terminator() {
        let sentences = split_sentences("ну короче говоря... давай съездим сегодня.");
        assert_eq!(sentences.len(), 2, "got: {sentences:?}");
        assert!(sentences[0].ends_with("..."), "got: {sentences:?}");
        assert!(sentences[1].starts_with("давай"), "got: {sentences:?}");
    }

    #[test]
    fn collapses_phrase_level_stutter() {
        let raw = "чтобы под каждую собиралась под каждую систему по-своему";
        assert_eq!(
            collapse_speech_stutters(raw),
            "чтобы под каждую систему по-своему"
        );
    }

    #[test]
    fn collapses_single_word_stutter() {
        assert_eq!(collapse_speech_stutters("мы мы пойдём"), "мы пойдём");
    }

    #[test]
    fn leaves_intentional_distinct_phrases() {
        let raw = "сначала под каждую систему потом под каждый сервис";
        assert_eq!(collapse_speech_stutters(raw), raw);
    }

    #[test]
    fn drops_whisper_prompt_echo_with_empty_terms() {
        let raw = "Русская диектовка. Неформальный разговор Термины.";
        assert!(clean_raw_transcription(raw).is_empty());
    }

    #[test]
    fn drops_transcription_that_repeats_initial_prompt() {
        let prompt = "Неформальный разговор. Veyro, React, послать.";
        let raw = "Неформальный разговор Veyro React";
        assert!(strip_prompt_echo(raw, Some(prompt)).is_empty());
    }

    #[test]
    fn keeps_real_speech_that_only_shares_prompt_words() {
        let prompt = "Неформальный разговор. Veyro, React.";
        let raw = "Привет, это неформальный разговор с другом.";
        assert_eq!(
            strip_prompt_echo(raw, Some(prompt)),
            "Привет, это неформальный разговор с другом."
        );
    }

    #[test]
    fn keeps_longer_speech_that_contains_prompt_substring() {
        let prompt = "Деловой стиль. Veyro, React.";
        let raw = "Деловой стиль общения с клиентом сегодня был очень формальным.";
        assert_eq!(strip_prompt_echo(raw, Some(prompt)), raw);
    }

    #[test]
    fn drops_legacy_language_prefix_echo() {
        let raw = "Русская диктовка. Деловой стиль. Термины:";
        assert!(clean_raw_transcription(raw).is_empty());
    }
}
