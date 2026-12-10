/// Where `name` stands in `text` as a whole word: no letter, digit, `_` or one
/// of `joins` (`$` in a JavaScript identifier) right before it or after it.
pub fn whole_word_at<'a>(
    text: &'a str,
    name: &'a str,
    joins: &'a [char],
) -> impl Iterator<Item = usize> + 'a {
    let word = move |c: char| c.is_alphanumeric() || c == '_' || joins.contains(&c);
    text.match_indices(name)
        .map(|(at, _)| at)
        .filter(move |&at| {
            !text[..at].chars().next_back().is_some_and(word)
                && !text[at + name.len()..].chars().next().is_some_and(word)
        })
}

/// Whether `text` holds `name` as a whole word, `joins` as in [`whole_word_at`].
pub fn names_word(text: &str, name: &str, joins: &[char]) -> bool {
    whole_word_at(text, name, joins).next().is_some()
}
