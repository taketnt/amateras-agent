//! Markdown-aware splitting with caller-defined measurement units.
fn fence_state_after(text: &str, carry: Option<&str>) -> Option<String> {
    let mut language = carry.map(str::to_owned);
    for line in text.lines() {
        if let Some(tag) = line.trim().strip_prefix("\x60\x60\x60") {
            language = if language.is_some() {
                None
            } else {
                Some(tag.split_whitespace().next().unwrap_or_default().to_owned())
            };
        }
    }
    language
}
fn open_link_bracket(text: &str) -> Option<usize> {
    let mut open = None;
    let mut destination = false;
    let mut chars = text.char_indices().peekable();
    while let Some((pos, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            ')' if destination => {
                destination = false;
                open = None
            }
            _ if destination => (),
            '[' if open.is_none() => open = Some(pos),
            ']' if open.is_some() && chars.peek().is_some_and(|&(_, c)| c == '(') => {
                destination = true;
                chars.next();
            }
            ']' => open = None,
            _ => (),
        }
    }
    open
}
fn table_header(lines: &[&str]) -> Option<usize> {
    for i in (1..lines.len()).rev() {
        if !lines[i].contains('|') {
            break;
        }
        let line = lines[i].trim();
        let line = line.strip_prefix('|').unwrap_or(line);
        let line = line.strip_suffix('|').unwrap_or(line);
        if line.contains('|')
            && lines[i - 1].contains('|')
            && line.split('|').all(|part| {
                let part = part.trim();
                let part = part.strip_prefix(':').unwrap_or(part);
                let part = part.strip_suffix(':').unwrap_or(part);
                !part.is_empty() && part.bytes().all(|b| b == b'-')
            })
        {
            return Some(i - 1);
        }
    }
    None
}
fn inside(head: &str, rest: &str) -> bool {
    head.trim_end_matches('\n')
        .rsplit('\n')
        .next()
        .is_some_and(|s| s.contains('|'))
        && rest
            .trim_start()
            .split('\n')
            .next()
            .is_some_and(|s| s.contains('|'))
}
fn table_split(
    text: &str,
    mut at: usize,
    prefix: &str,
    limit: usize,
    measure: &dyn Fn(&str) -> usize,
) -> usize {
    let (head, rest) = text.split_at(at);
    if !rest.is_empty() && !rest.starts_with('\n') {
        if let Some(start) = head.rfind('\n').filter(|&i| i > 0) {
            let end = at + rest.find('\n').unwrap_or(rest.len());
            let rows = prefix
                .split_terminator('\n')
                .chain(text[..end].split('\n'))
                .collect::<Vec<_>>();
            if table_header(&rows).is_some() {
                at = start
            }
        }
    }
    let (head, rest) = text.split_at(at);
    if !inside(head, rest) {
        return at;
    }
    let mut lines = head.split('\n').collect::<Vec<_>>();
    lines.push(rest.trim_start().split('\n').next().unwrap_or_default());
    if let Some(i) = table_header(&lines).filter(|i| *i > 0) {
        let start = lines[..i].iter().map(|s| s.len() + 1).sum::<usize>();
        let table = text[start..]
            .split('\n')
            .take_while(|s| s.contains('|'))
            .collect::<Vec<_>>()
            .join("\n");
        if i + 3 >= lines.len() || measure(&table) <= limit {
            return start;
        }
    }
    at
}
fn next_header(
    head: &str,
    rest: &str,
    limit: usize,
    measure: &dyn Fn(&str) -> usize,
) -> Option<String> {
    if !inside(head, rest) {
        return None;
    }
    let lines = head.trim_end_matches('\n').split('\n').collect::<Vec<_>>();
    let i = table_header(&lines)?;
    let header = format!("{}\n{}", lines[i], lines[i + 1]);
    (measure(&header) <= limit).then_some(header)
}
/// Byte offset of a whole-character prefix. Always make progress for tiny budgets.
pub fn fitting_prefix(text: &str, budget: usize, measure: &dyn Fn(&str) -> usize) -> usize {
    let (mut low, mut high) = (0, text.len());
    while low < high {
        let mut mid = low + (high - low).div_ceil(2);
        while !text.is_char_boundary(mid) {
            mid += 1
        }
        if measure(&text[..mid]) <= budget {
            low = mid
        } else {
            high = mid - 1;
            while !text.is_char_boundary(high) {
                high -= 1
            }
        }
    }
    low
}
fn adjust_boundary(text: &str, limit: usize) -> usize {
    let region = &text[..limit];
    let n = region.chars().count();
    let mut at = region
        .rfind('\n')
        .filter(|&i| region[..i].chars().count() >= n / 2)
        .or_else(|| region.rfind(' '))
        .filter(|&i| i > 0)
        .unwrap_or(limit);
    loop {
        let candidate = &text[..at];
        let backticks = candidate.matches('\x60').count() - candidate.matches("\\\x60").count();
        let tick = if backticks % 2 == 1 {
            candidate
                .rmatch_indices('\x60')
                .map(|(i, _)| i)
                .find(|&i| !candidate[..i].ends_with('\\'))
        } else {
            None
        };
        let mut next = at;
        for pos in [tick, open_link_bracket(candidate)].into_iter().flatten() {
            if let Some(i) = candidate[..pos].rfind([' ', '\n']) {
                if candidate[..i].chars().count() > n / 4 {
                    next = i
                }
            }
        }
        if next == at {
            return at;
        }
        at = next
    }
}
pub fn chunk_markdown_message(
    content: &str,
    max_length: usize,
    len_fn: Option<&dyn Fn(&str) -> usize>,
) -> Vec<String> {
    let default_len = |s: &str| s.chars().count();
    let measure = len_fn.unwrap_or(&default_len);
    if measure(content) <= max_length {
        return vec![content.to_owned()];
    }
    const CLOSE: &str = "\n\x60\x60\x60";
    let limit = max_length.saturating_sub(12);
    let mut chunks = Vec::new();
    let mut remaining = content;
    let mut language: Option<String> = None;
    let mut header: Option<String> = None;
    let mut mid_line = false;
    while !remaining.is_empty() {
        let prefix = match (&header, &language) {
            (Some(h), _) => format!("{h}\n"),
            (_, Some(l)) => format!("\x60\x60\x60{l}\n"),
            _ => String::new(),
        };
        let units = measure(&prefix);
        let mut room = limit.saturating_sub(units).saturating_sub(measure(CLOSE));
        if room == 0 {
            room = (max_length / 2).max(1)
        }
        if units.saturating_add(measure(remaining)) <= limit {
            let mut last = prefix + remaining;
            if language.is_some() && fence_state_after(remaining, language.as_deref()).is_some() {
                last.push_str(CLOSE)
            }
            chunks.push(last);
            break;
        }
        let end = fitting_prefix(remaining, room, measure)
            .max(remaining.chars().next().unwrap().len_utf8());
        let mut at = adjust_boundary(remaining, end);
        if fence_state_after(&remaining[..at], language.as_deref()).is_none() {
            at = table_split(remaining, at, &prefix, limit, measure);
        }
        let (body, rest) = remaining.split_at(at);
        remaining = rest.trim_start();
        let mut full = prefix + body;
        language = fence_state_after(body, language.as_deref());
        let breaks = rest[..rest.len() - remaining.len()].matches('\n').count()
            + usize::from(body.ends_with('\n'));
        header = if language.is_some() || breaks > 1 {
            None
        } else if mid_line {
            let tail = body.split_once('\n').map_or("", |(_, s)| s);
            if header.is_some()
                && remaining
                    .split('\n')
                    .next()
                    .is_some_and(|s| s.contains('|'))
                && tail.lines().all(|line| line.contains('|'))
            {
                header
            } else {
                next_header(tail, remaining, max_length / 4, measure)
            }
        } else {
            next_header(&full, remaining, max_length / 4, measure)
        };
        mid_line = breaks == 0;
        if language.is_some() {
            full.push_str(CLOSE)
        }
        chunks.push(full)
    }
    let total = chunks.len();
    if total > 1 {
        for (i, chunk) in chunks.iter_mut().enumerate() {
            chunk.push_str(&format!(" ({}/{total})", i + 1))
        }
    }
    chunks
}
