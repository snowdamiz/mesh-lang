from MatchTokens import slice_text
from ParserRuntime.Cursor import ScanInput, byte, digit, scan_while
from ParserRuntime.Timestamp import calendar_time

fn valid(text :: String, format :: String) -> Bool do
  case calendar_time(text, format, 2000) do
    Ok(_) -> true
    Err(_) -> false
  end
end

fn pair(source :: ScanInput, at :: Int, max :: Int) -> Bool do
  let first = byte(source, at)
  let second = byte(source, at + 1)
  digit(first) && digit(second) && (first - 48) * 10 + second - 48 <= max
end

fn clock_at(source :: ScanInput, at :: Int) -> Bool do
  pair(source, at, 23)
    && byte(source, at + 2) == 58
    && pair(source, at + 3, 59)
    && byte(source, at + 5) == 58
    && pair(source, at + 6, 59)
end

fn horizontal_space(c :: Int) -> Bool do
  c == 32 || c == 9
end

fn iso_zone(source :: ScanInput, at :: Int) -> Int do
  let c = byte(source, at)
  if c == 90 || c == 122 do
    return at + 1
  end
  if (c != 43 && c != 45) || !pair(source, at + 1, 23) do
    return at
  end
  let minutes = if byte(source, at + 3) == 58 do
    at + 4
  else
    at + 3
  end
  if !pair(source, minutes, 59) do
    return at
  end
  minutes + 2
end

fn iso_ends(source :: ScanInput, at :: Int) -> List<Int> do
  let date_end = at + 10
  if scan_while(source, at, at + 4, digit) != at + 4
    || !pair(source, at + 5, 12)
    || byte(source, at + 7) != 45
    || !pair(source, at + 8, 31) do
    return []
  end
  let date = slice_text(source, at, date_end)
  if !valid(date <> "T00:00:00Z", "iso8601") do
    return []
  end
  let sep = byte(source, date_end)
  let clock = date_end + 1
  if (sep != 32 && sep != 84 && sep != 116) || !clock_at(source, clock) do
    return [date_end]
  end
  let seconds = clock + 8
  let fraction = if byte(source, seconds) == 46 do
    scan_while(source, seconds + 1, source.size, digit)
  else
    seconds
  end
  let time_end = if fraction == seconds + 1 do
    seconds
  else
    fraction
  end
  let stop = iso_zone(source, time_end)
  let zoned = if stop > time_end do
    [stop]
  else
    []
  end
  let fractional = if time_end > seconds do
    [time_end]
  else
    []
  end
  zoned ++ fractional ++ [seconds, date_end]
end

fn apache_ends(source :: ScanInput, at :: Int) -> List<Int> do
  let bracket = byte(source, at) == 91
  let start = if bracket do
    at + 1
  else
    at
  end
  let slash = if byte(source, start + 1) == 47 do
    start + 1
  else
    start + 2
  end
  let clock = slash + 10
  let clock_end = clock + 8
  if !digit(byte(source, start)) || byte(source, slash) != 47 || !clock_at(source, clock) do
    return []
  end
  let zone = scan_while(source, clock_end, source.size, horizontal_space)
  let zone_end = zone + 5
  let sign = byte(source, zone)
  if zone == clock_end
    || (sign != 43 && sign != 45)
    || !pair(source, zone + 1, 23)
    || !pair(source, zone + 3, 59)
    || (bracket && byte(source, zone_end) != 93) do
    return []
  end
  let text = slice_text(source, start, clock_end) <> " " <> slice_text(source, zone, zone_end)
  if !valid(text, "apache") do
    []
  else if bracket do
    [zone_end + 1]
  else
    [zone_end]
  end
end

fn syslog_ends(source :: ScanInput, at :: Int) -> List<Int> do
  let month_end = at + 3
  let day = scan_while(source, month_end, source.size, horizontal_space)
  if day == month_end || !digit(byte(source, day)) do
    return []
  end
  let day_end = if digit(byte(source, day + 1)) do
    day + 2
  else
    day + 1
  end
  let clock = scan_while(source, day_end, source.size, horizontal_space)
  if clock == day_end || !clock_at(source, clock) do
    return []
  end
  let stop = clock + 8
  let text = slice_text(source, at, month_end)
    <> " "
    <> slice_text(source, day, day_end)
    <> " "
    <> slice_text(source, clock, stop)
  if valid(text, "syslog") do
    [stop]
  else
    []
  end
end

pub fn time_ends(source :: ScanInput, at :: Int) -> List<Int> do
  if digit(byte(source, at)) && byte(source, at + 4) == 45 do
    iso_ends(source, at)
  else if digit(byte(source, at)) || byte(source, at) == 91 do
    apache_ends(source, at)
  else
    syslog_ends(source, at)
  end
end
