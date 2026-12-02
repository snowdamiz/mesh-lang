from ParserRuntime.Cursor import (
  ScanInput,
  byte,
  digit,
  scan_while,
  scan_input,
  slice
)

fn month(text :: String) -> String!String do
  case text do
    "Jan" -> Ok("01")
    "Feb" -> Ok("02")
    "Mar" -> Ok("03")
    "Apr" -> Ok("04")
    "May" -> Ok("05")
    "Jun" -> Ok("06")
    "Jul" -> Ok("07")
    "Aug" -> Ok("08")
    "Sep" -> Ok("09")
    "Oct" -> Ok("10")
    "Nov" -> Ok("11")
    "Dec" -> Ok("12")
    _ -> Err("invalid month")
  end
end

fn iso(text :: String) -> Int!String do
  let stop = String.length(text)
  let zone = stop - 5
  let normalized = if zone >= 19 do
    let sign = String.slice(text, zone, zone + 1)
    if sign == "+" || sign == "-" do
      let suffix = timezone(String.slice(text, zone, stop))?
      String.slice(text, 0, zone) <> suffix
    else
      text
    end
  else
    text
  end
  let parsed = DateTime.from_iso8601(normalized)?
  Ok(DateTime.to_unix_ms(parsed))
end

fn timezone(text :: String) -> String!String do
  let src = scan_input(text)
  let sign = byte(src, 0)
  if src.size == 5 && (sign == 43 || sign == 45) && scan_while(src, 1, 5, digit) == 5 do
    let head = slice(src, 0, 3)?
    let minutes = slice(src, 3, 5)?
    Ok(head <> ":" <> minutes)
  else if text == "GMT" || text == "UT" || text == "UTC" || text == "Z" do
    Ok("Z")
  else
    Err("invalid timezone")
  end
end

fn day(text :: String) -> String do
  if String.length(text) == 1 do
    "0" <> text
  else
    text
  end
end

fn apache(raw :: String) -> Int!String do
  let text = if String.starts_with(raw, "[") && String.ends_with(raw, "]") do
    String.slice(raw, 1, String.length(raw) - 1)
  else
    raw
  end
  let parts = String.split(text, "/")
  if List.length(parts) != 3 do
    return Err("invalid Apache timestamp")
  end
  let mon = month(List.get(parts, 1))?
  let time = List.get(parts, 2)
  if String.length(time) != 19
    || String.slice(time, 4, 5) != ":"
    || String.slice(time, 13, 14) != " " do
    return Err("invalid Apache timestamp")
  end
  let zone = timezone(String.slice(time, 14, 19))?
  iso(String.slice(time, 0, 4)
    <> "-"
    <> mon
    <> "-"
    <> day(List.get(parts, 0))
    <> "T"
    <> String.slice(time, 5, 13)
    <> zone)
end

fn syslog(text :: String, year :: Int) -> Int!String do
  let parts = List.filter(String.split(text, " "), fn part -> part != "" end)
  if List.length(parts) != 3 do
    return Err("invalid syslog timestamp")
  end
  let mon = month(List.get(parts, 0))?
  iso("#{year}-" <> mon <> "-" <> day(List.get(parts, 1)) <> "T" <> List.get(parts, 2) <> "Z")
end

fn weekday_offset(parts :: List<String>) -> Int do
  case List.get(parts, 0) do
    "Mon," -> 1
    "Tue," -> 1
    "Wed," -> 1
    "Thu," -> 1
    "Fri," -> 1
    "Sat," -> 1
    "Sun," -> 1
    _ -> 0
  end
end

fn rfc2822(text :: String) -> Int!String do
  let parts = List.filter(String.split(text, " "), fn part -> part != "" end)
  if List.length(parts) == 0 do
    return Err("invalid RFC 2822 timestamp")
  end
  let at = weekday_offset(parts)
  if List.length(parts) != at + 5 do
    return Err("invalid RFC 2822 timestamp")
  end
  let mon = month(List.get(parts, at + 1))?
  let zone = timezone(List.get(parts, at + 4))?
  iso(List.get(parts, at + 2)
    <> "-"
    <> mon
    <> "-"
    <> day(List.get(parts, at))
    <> "T"
    <> List.get(parts, at + 3)
    <> zone)
end

pub fn calendar_time(text :: String, format :: String, year :: Int) -> Int!String do
  case format do
    "iso8601" -> iso(text)
    "rfc3339" -> iso(text)
    "syslog" ->
      case iso(text) do
        Ok(value)
        Err(_) -> syslog(text, year)
      end
    "apache" -> apache(text)
    "rfc2822" -> rfc2822(text)
    "auto" ->
      case iso(text) do
        Ok(value)
        Err(_) ->
          case syslog(text, year) do
            Ok(value)
            Err(_) -> apache(text)
          end
      end
    _ -> Err("unknown calendar timestamp format")
  end
end

fn calendar_match(src :: ScanInput, at :: Int, stop :: Int, format :: String) -> Int do
  if stop > src.size || stop <= at do
    return at
  end
  case slice(src, at, stop) do
    Ok(text) ->
      # A leap year allows a valid yearless February 29 through the lexer.
      case calendar_time(text, format, 2000) do
        Ok(_) -> stop
        Err(_) -> at
      end
    Err(_) -> at
  end
end

fn iso_end(src :: ScanInput, at :: Int) -> Int do
  let time = at + 19
  let zone = if byte(src, time) == 46 do
    scan_while(src, time + 1, src.size, digit)
  else
    time
  end
  case byte(src, zone) do
    90 -> calendar_match(src, at, zone + 1, "iso8601")
    122 -> calendar_match(src, at, zone + 1, "iso8601")
    43 -> iso_offset_end(src, at, zone)
    45 -> iso_offset_end(src, at, zone)
    _ -> at
  end
end

fn iso_offset_end(src :: ScanInput, at :: Int, zone :: Int) -> Int do
  let width = if byte(src, zone + 3) == 58 do
    6
  else
    5
  end
  calendar_match(src, at, zone + width, "iso8601")
end

fn apache_end(src :: ScanInput, at :: Int) -> Int do
  let start = if byte(src, at) == 91 do
    at + 1
  else
    at
  end
  let day_end = if byte(src, start + 1) == 47 do
    start + 1
  else
    start + 2
  end
  if byte(src, day_end) != 47 do
    return at
  end
  let stop = day_end + 24
  if start == at do
    calendar_match(src, at, stop, "apache")
  else if byte(src, stop) == 93 do
    calendar_match(src, at, stop + 1, "apache")
  else
    at
  end
end

fn syslog_end(src :: ScanInput, at :: Int) -> Int do
  if byte(src, at + 3) != 32 do
    return at
  end
  let start = if byte(src, at + 4) == 32 do
    at + 5
  else
    at + 4
  end
  let after_day = if digit(byte(src, start + 1)) do
    start + 2
  else
    start + 1
  end
  if byte(src, after_day) != 32 do
    return at
  end
  calendar_match(src, at, after_day + 9, "syslog")
end

pub fn time_hole_end(src :: ScanInput, at :: Int) -> Int do
  let c = byte(src, at)
  if c == 91 do
    return apache_end(src, at)
  end
  if digit(c) do
    if byte(src, at + 4) == 45 do
      iso_end(src, at)
    else
      apache_end(src, at)
    end
  else
    syslog_end(src, at)
  end
end
