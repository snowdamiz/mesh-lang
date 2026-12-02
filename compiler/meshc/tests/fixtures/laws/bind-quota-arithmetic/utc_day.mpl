fn millis_per_day() -> Int = 86_400_000
pub fn utc_day(unix_ms :: Int) -> Int = unix_ms / millis_per_day()
