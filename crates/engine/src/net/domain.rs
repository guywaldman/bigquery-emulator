pub(super) fn host(input: &str) -> Option<&str> {
    let input = input.trim_matches(|c: char| c.is_ascii_whitespace());
    let bytes = input.as_bytes();
    let mut begin = 0;
    let mut end = bytes.len();
    let mut scheme = true;
    let slash = |b| b == b'/' || b == b'\\';
    if bytes.len() >= 2 && slash(bytes[0]) && slash(bytes[1]) {
        begin = 2;
        scheme = false;
    }
    let mut i = begin;
    while i < end {
        match bytes[i] {
            b'/' | b'\\' | b'?' | b'#' => {
                end = i;
                break;
            }
            b':' if scheme => {
                if i + 2 < end && slash(bytes[i + 1]) && slash(bytes[i + 2]) {
                    i += 2;
                    begin = i + 1;
                }
                scheme = false;
            }
            b'@' => begin = i + 1,
            _ => {}
        }
        i += 1;
    }
    let mut port_start = begin;
    if port_start < end && bytes[port_start] == b'[' {
        port_start += 1;
        while port_start < end {
            let b = bytes[port_start];
            port_start += 1;
            if b == b'[' || b == b']' {
                break;
            }
        }
    }
    if let Some(pos) = bytes[port_start..end].iter().position(|&b| b == b':') {
        end = port_start + pos;
    }
    while begin < end && bytes[begin] == b'.' {
        begin += 1;
    }
    while end > begin + 1 && bytes[end - 1] == b'.' && bytes[end - 2] == b'.' {
        end -= 1;
    }
    (begin < end).then(|| &input[begin..end])
}

fn domain_parts(input: &str, registered: bool) -> Option<&str> {
    use std::borrow::Cow;

    let host = host(input)?;
    let normalized = if !host.is_ascii() {
        idna::domain_to_ascii_cow(host.as_bytes(), idna::AsciiDenyList::EMPTY).ok()?
    } else if host.bytes().any(|c| c.is_ascii_uppercase()) {
        Cow::Owned(host.to_ascii_lowercase())
    } else {
        Cow::Borrowed(host)
    };
    let name = normalized.strip_suffix('.').unwrap_or(&normalized);
    if name.is_empty() || name.starts_with('.') || name.ends_with('.') || name.contains("..") {
        return None;
    }

    let mut candidate = name;
    let suffix = loop {
        let suffix = psl::suffix(candidate.as_bytes())?;
        match suffix.typ() {
            Some(psl::Type::Icann) => break suffix,
            Some(psl::Type::Private) => {
                let private = &candidate[candidate.len() - suffix.as_bytes().len()..];
                candidate = private.split_once('.')?.1;
            }
            None => return None,
        }
    };
    let suffix_labels = suffix.as_bytes().iter().filter(|&&b| b == b'.').count() + 1;
    let count = suffix_labels + usize::from(registered);
    let mut separators = host
        .char_indices()
        .rev()
        .filter(|(_, c)| matches!(c, '.' | '。' | '．' | '｡'));
    if host.ends_with(['.', '。', '．', '｡']) {
        separators.next();
    }
    let mut remaining = count;
    for (i, c) in separators {
        remaining -= 1;
        if remaining == 0 {
            return Some(&host[i + c.len_utf8()..]);
        }
    }
    (remaining == 1).then_some(host)
}

pub(super) fn public_suffix(input: &str) -> Option<&str> {
    domain_parts(input, false)
}

pub(super) fn reg_domain(input: &str) -> Option<&str> {
    domain_parts(input, true)
}
