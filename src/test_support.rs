use chrono::{DateTime, Local, NaiveDateTime};

pub fn parse_datetime(s: &str) -> DateTime<Local> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .unwrap()
        .and_local_timezone(Local)
        .unwrap()
}
