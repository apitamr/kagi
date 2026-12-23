/*!
 * The structure of unfinished JSON up to the cursor: what is open, by which keys, and whether a key or
 * a value comes next. MongoDB's commands and Elasticsearch's bodies complete by it.
 */

/// A container open at the cursor.
#[derive(Debug, Default)]
pub(super) struct Open {
    /// An array's, not an object's.
    pub(super) array: bool,
    /// The key whose value is being written, or was last.
    pub(super) key: Option<String>,
    /// Keys written so far.
    pub(super) keys: usize,
    /// Whether the next string is a key (an object's, after `{` or `,`).
    pub(super) wants_key: bool,
}

/// What the text before the cursor holds.
#[derive(Debug, Default)]
pub(super) struct Read {
    /// The containers open, outermost first; the key one is the value of is the `Open::key` of the one before.
    pub(super) stack: Vec<Open>,
    /// Whether the cursor is inside a string.
    pub(super) in_string: bool,
    /// Where the string the cursor is in starts its text, in bytes.
    pub(super) string_from: Option<usize>,
    /// The outer object's first key: a MongoDB command's name.
    pub(super) command: Option<String>,
    /// That first key's value where it is a string: a MongoDB command's collection.
    pub(super) collection: Option<String>,
}

/**
 * Reads JSON's structure up to the end of `before`, forgiving what is unfinished; strings are sliced,
 * not built, so only the keys kept are owned.
 */
pub(super) fn read(before: &str) -> Read {
    let mut read = Read::default();
    let mut chars = before.char_indices();
    // Where the open string's text starts, and whether it has an escape.
    let mut string: Option<(usize, bool)> = None;
    while let Some((at, c)) = chars.next() {
        if let Some((start, escaped)) = &mut string {
            match c {
                '\\' => {
                    *escaped = true;
                    chars.next();
                }
                '"' => {
                    let text = unescape(&before[*start..at], *escaped);
                    string = None;
                    finish_string(&mut read, text);
                }
                _ => {}
            }
            continue;
        }
        match c {
            '"' => string = Some((at + 1, false)),
            '{' | '[' => read.stack.push(Open {
                array: c == '[',
                wants_key: c == '{',
                ..Open::default()
            }),
            '}' | ']' => {
                read.stack.pop();
            }
            ':' => {
                if let Some(top) = read.stack.last_mut() {
                    top.wants_key = false;
                }
            }
            ',' => {
                if let Some(top) = read.stack.last_mut() {
                    top.wants_key = !top.array;
                }
            }
            _ => {}
        }
    }
    if let Some((start, _)) = string {
        read.in_string = true;
        read.string_from = Some(start);
    }
    read
}

fn unescape(text: &str, escaped: bool) -> std::borrow::Cow<'_, str> {
    if !escaped {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    std::borrow::Cow::Owned(out)
}

fn finish_string(read: &mut Read, text: std::borrow::Cow<'_, str>) {
    let depth = read.stack.len();
    let Some(top) = read.stack.last_mut() else {
        return;
    };
    if top.wants_key {
        if depth == 1 && top.keys == 0 {
            read.command = Some(text.clone().into_owned());
        }
        top.keys += 1;
        top.key = Some(text.into_owned());
    } else if depth == 1 && top.keys == 1 && top.key == read.command {
        read.collection = Some(text.into_owned());
    }
}

/**
 * Each open container's role, outermost first: the outer object's is `root`; an object that is `key`'s
 * value in one of role `r` is `step(r, key)`; an array's element likewise `elements(r, key)`; else `other`.
 */
pub(super) fn roles<R: Copy>(
    read: &Read,
    root: R,
    other: R,
    step: impl Fn(R, &str) -> R,
    elements: impl Fn(R, &str) -> R,
) -> Vec<R> {
    let mut roles: Vec<R> = Vec::with_capacity(read.stack.len());
    for at in 0..read.stack.len() {
        let role = match at.checked_sub(1).and_then(|outer| read.stack.get(outer)) {
            None => root,
            Some(outer) if outer.array => {
                // The array's own role was set by the object holding it.
                let holder = at.checked_sub(2).and_then(|h| read.stack.get(h));
                match (holder, at.checked_sub(2).and_then(|h| roles.get(h))) {
                    (Some(holder), Some(&role)) if !holder.array => {
                        elements(role, holder.key.as_deref().unwrap_or_default())
                    }
                    _ => other,
                }
            }
            Some(outer) => {
                let role = roles.get(at - 1).copied().unwrap_or(other);
                step(role, outer.key.as_deref().unwrap_or_default())
            }
        };
        roles.push(role);
    }
    roles
}
