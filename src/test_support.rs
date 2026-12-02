use jiff::{civil::DateTime, tz::TimeZone, ZonedDateTime};

pub fn parse_datetime(s: &str) -> ZonedDateTime {
    DateTime::strptime("%Y-%m-%d %H:%M:%S", s)
        .unwrap()
        .to_zoned_datetime(TimeZone::system())
        .unwrap()
}
