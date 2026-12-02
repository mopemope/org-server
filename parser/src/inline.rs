use crate::{Content, Pos, Row};

/// Return the end byte offset and fields of a bracket link at the cursor.
fn link_at(text: &str, start: usize, last_close: usize) -> Option<(usize, &str, Option<&str>)> {
    let body = text.get(start..)?.strip_prefix("[[")?;
    let mut escaped = false;
    for (offset, byte) in body.bytes().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' => escaped = true,
            b'[' => return None,
            b']' => {
                let next = start + 2 + offset + 1;
                let target = &body[..offset];
                if text[next..].starts_with(']') {
                    return Some((next + 1, target, None));
                }
                if !text[next..].starts_with('[') || next + 1 > last_close {
                    return None;
                }
                let description = &text[next + 1..];
                let length = description.find("]]")?;
                return Some((next + 1 + length + 2, target, Some(&description[..length])));
            }
            _ => {}
        }
    }
    None
}

fn closes_literal(text: &str, index: usize) -> bool {
    text[..index]
        .chars()
        .next_back()
        .is_some_and(|c| !c.is_whitespace())
        && text[index + 1..]
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || c == '\\' || "-.,:!?;'\")}[".contains(c))
}

fn literal_end(text: &str, start: usize, marker: char, last_close: usize) -> Option<usize> {
    if last_close <= start + 1
        || text[..start]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace() && !"-('\"{".contains(c))
        || text[start + 1..].starts_with(char::is_whitespace)
    {
        return None;
    }
    text[start + 1..].char_indices().find_map(|(offset, ch)| {
        let index = start + 1 + offset;
        (offset > 0 && ch == marker && closes_literal(text, index)).then_some(index + 1)
    })
}

pub(crate) fn parse_row(text: &str, line: usize, column: usize) -> Row {
    let pos = Pos::new(column, line);
    let mut contents = Vec::new();
    let mut plain_start = 0;
    let mut col = column;
    let trimmed = text.trim_start_matches([' ', '\t']);
    let literal_line = trimmed
        .strip_prefix(['#', ':'])
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']));
    if !literal_line
        && text.contains("[[")
        && let Some(last_close) = text.rfind("]]")
    {
        // Bound unsuccessful scans of incomplete markup by the last possible
        // closing delimiter. Successful scans advance over the entire object.
        let mut last_literal = [0; 2];
        for (i, mark) in text.match_indices(['=', '~']) {
            if closes_literal(text, i) {
                last_literal[usize::from(mark == "~")] = i;
            }
        }
        let mut cursor = 0;
        while let Some(offset) = text[cursor..].find(['[', '=', '~']) {
            let start = cursor + offset;
            cursor = start + 1;
            let marker = char::from(text.as_bytes()[start]);
            if marker != '[' {
                if let Some(end) = literal_end(
                    text,
                    start,
                    marker,
                    last_literal[usize::from(marker == '~')],
                ) {
                    cursor = end;
                }
                continue;
            }
            let Some((end, target, desc)) = link_at(text, start, last_close) else {
                continue;
            };
            if plain_start < start {
                let plain = &text[plain_start..start];
                contents.push(Content::Text(Pos::new(col, line), plain.to_owned()));
                col += plain.chars().count();
            }
            contents.push(Content::Hyperlink(
                Pos::new(col, line),
                target.to_owned(),
                desc.map(str::to_owned),
            ));
            col += text[start..end].chars().count();
            plain_start = end;
            cursor = end;
        }
    }
    if plain_start < text.len() {
        contents.push(Content::Text(
            Pos::new(col, line),
            text[plain_start..].to_owned(),
        ));
    }
    Row { pos, contents }
}
