use jiff::Timestamp;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

/// A time as the database keeps it: `2026-12-23T10:00:00.123Z`, always to the millisecond.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp(Timestamp);

impl Stamp {
    pub fn now() -> Self {
        Timestamp::now().into()
    }

    pub fn get(self) -> Timestamp {
        self.0
    }
}

impl From<Timestamp> for Stamp {
    fn from(time: Timestamp) -> Self {
        // Dropping the rest now means a time reads back exactly as it was given out.
        Self(Timestamp::from_millisecond(time.as_millisecond()).unwrap_or(time))
    }
}

impl ToSql for Stamp {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(format!("{:.3}", self.0).into())
    }
}

impl FromSql for Stamp {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()?
            .parse()
            .map(Self)
            .map_err(FromSqlError::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_stored_at_one_width_and_read_back_exactly() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        for (time, text) in [
            ("2026-12-23T10:00:00Z", "2026-12-23T10:00:00.000Z"),
            ("2026-12-23T10:00:00.1239Z", "2026-12-23T10:00:00.123Z"),
        ] {
            let stamp = Stamp::from(time.parse::<Timestamp>().unwrap());
            let (stored, back) = connection
                .query_row("SELECT ?1, ?1", [stamp], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Stamp>(1)?))
                })
                .unwrap();
            assert_eq!(stored, text);
            assert_eq!(back, stamp);
        }
    }
}
