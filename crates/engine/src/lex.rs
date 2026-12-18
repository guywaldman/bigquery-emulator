pub(super) struct Token {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) text: String,
    pub(super) quoted: bool,
}

pub(super) fn tokens(sql: &str, google_sql: bool) -> Vec<Token> {
    let b = sql.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b[i] == b'-' && b.get(i + 1) == Some(&b'-') || google_sql && b[i] == b'#' {
            i += if b[i] == b'#' { 1 } else { 2 };
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && &b[i..i + 2] != b"*/" {
                i += 1;
            }
            i = (i + 2).min(b.len());
            continue;
        }
        let start = i;
        if b[i] == b'\'' || b[i] == b'"' || google_sql && b[i] == b'`' {
            let q = b[i];
            i += 1;
            while i < b.len() {
                if b[i] == q {
                    i += 1;
                    if b.get(i) == Some(&q) {
                        i += 1;
                    } else {
                        break;
                    }
                } else if b[i] == b'\\' && i + 1 < b.len() {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if (q == b'"' || google_sql) && i > start + 1 && b[i - 1] == q {
                result.push(Token {
                    start,
                    end: i,
                    text: sql[start + 1..i - 1]
                        .replace(&format!("{0}{0}", q as char), &(q as char).to_string()),
                    quoted: true,
                });
            }
            continue;
        }
        if b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] >= 128 {
            i += 1;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] >= 128) {
                i += 1;
            }
        } else {
            i += 1;
        }
        result.push(Token {
            start,
            end: i,
            text: sql[start..i].to_owned(),
            quoted: false,
        });
    }
    result
}
