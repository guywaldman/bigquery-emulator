use duckdb::Connection;

pub(super) struct Transaction<'a> {
    db: &'a Connection,
    active: bool,
}
impl<'a> Transaction<'a> {
    pub(super) fn begin(db: &'a Connection) -> crate::Result<Self> {
        db.execute_batch("BEGIN TRANSACTION")?;
        Ok(Self { db, active: true })
    }
    pub(super) fn commit(mut self) -> crate::Result<()> {
        self.db.execute_batch("COMMIT")?;
        self.active = false;
        Ok(())
    }
}
impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.db.execute_batch("ROLLBACK");
        }
    }
}

use crate::lex;

pub(super) struct Clause {
    start: usize,
    end: usize,
    star_end: Option<usize>,
}
impl Clause {
    pub(super) fn action_star(&self) -> bool {
        self.star_end.is_some()
    }
    pub(super) fn rewrite(&self, sql: &str, keyword: &str) -> String {
        if let Some(star_end) = self.star_end
            && ["INSERT", "UPDATE", "DELETE"]
                .iter()
                .any(|word| keyword.eq_ignore_ascii_case(word))
        {
            return format!(
                "{}RETURNING *, '{}' AS `ACTION`{}",
                &sql[..self.start],
                keyword.to_ascii_uppercase(),
                &sql[star_end..]
            );
        }
        format!("{}RETURNING{}", &sql[..self.start], &sql[self.end..])
    }
}

pub(super) fn parse(sql: &str) -> Option<Clause> {
    if !googlesql::is_dml(sql)
        || !sql
            .as_bytes()
            .windows(6)
            .any(|w| w.eq_ignore_ascii_case(b"RETURN"))
    {
        return None;
    }
    let tokens = lex::tokens(sql, true);
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        if token.quoted {
            continue;
        }
        match token.text.as_str() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            _ if depth == 0
                && token.text.eq_ignore_ascii_case("THEN")
                && tokens.get(index + 1).is_some_and(|next| {
                    !next.quoted && next.text.eq_ignore_ascii_case("RETURN")
                }) =>
            {
                let tail = &tokens[index + 2..];
                let word = |i: usize, value: &str| {
                    tail.get(i)
                        .is_some_and(|t| !t.quoted && t.text.eq_ignore_ascii_case(value))
                };
                let star_end = if word(0, "WITH")
                    && word(1, "ACTION")
                    && tail.get(2).is_some_and(|t| t.text == "*")
                    && (tail.len() == 3 || tail.len() == 4 && tail[3].text == ";")
                {
                    Some(tail[2].end)
                } else {
                    None
                };
                return Some(Clause {
                    start: token.start,
                    end: tokens[index + 1].end,
                    star_end,
                });
            }
            _ => {}
        }
    }
    None
}
