from ParserRuntime.Cursor import (
  ScanInput,
  byte,
  digit,
  hex_digit,
  min_int,
  scan_while,
  scan_input,
  slice
)

type Address do
  V4(List<String>)
  V6(List<Int>)
end

fn octet(part :: String) -> Int!String do
  let n = String.length(part)
  if n == 0 || n > 3 || (n > 1 && String.starts_with(part, "0")) do
    return Err("invalid IPv4 octet")
  end
  let src = scan_input(part)
  if scan_while(src, 0, n, digit) != src.size do
    return Err("invalid IPv4 octet")
  end
  let value = Option.ok_or(String.to_int(part), "invalid IPv4 octet")?
  if value > 255 do
    Err("invalid IPv4 octet")
  else
    Ok(value)
  end
end

fn ipv4(text :: String) -> List<String>!String do
  let parts = String.split(text, ".")
  if List.length(parts) != 4 do
    return Err("invalid IPv4 address")
  end
  for part in parts do
    case octet(part) do
      Err(e) -> return Err(e)
      Ok(_) -> ()
    end
  end
  Ok(parts)
end

fn read_groups(parts :: List<String>,
  allow_ipv4 :: Bool,
  groups :: List<Int>) -> List<Int>!String do
  if List.length(parts) == 0 do
    return Ok(List.reverse(groups))
  end
  let head = List.head(parts)
  let rest = List.tail(parts)
  if allow_ipv4 && List.length(rest) == 0 && String.contains(head, ".") do
    let ip = ipv4(head)?
    let first = octet(List.get(ip, 0))?
    let second = octet(List.get(ip, 1))?
    let third = octet(List.get(ip, 2))?
    let fourth = octet(List.get(ip, 3))?
    return Ok(List.reverse([third * 256 + fourth, first * 256 + second] ++ groups))
  end
  let src = scan_input(head)
  if src.size == 0 || src.size > 4 || scan_while(src, 0, src.size, hex_digit) != src.size do
    return Err("invalid IPv6 group")
  end
  let normalized = scan_input(String.to_lower(head))
  let value = List.reduce(normalized.bytes,
    0,
    fn acc, c -> acc * 16
      + if digit(c) do
        c - 48
      else
        c - 87
      end end)
  read_groups(rest, allow_ipv4, [value] ++ groups)
end

fn groups(text :: String, allow_ipv4 :: Bool) -> List<Int>!String do
  if text == "" do
    Ok([])
  else
    read_groups(String.split(text, ":"), allow_ipv4, [])
  end
end

fn address(text :: String) -> Address!String do
  if !String.contains(text, ":") do
    let parts = ipv4(text)?
    return Ok(V4(parts))
  end
  let sides = String.split(text, "::")
  case List.length(sides) do
    1 ->
      let all = groups(text, true)?
      if List.length(all) == 8 do
        Ok(V6(all))
      else
        Err("invalid IPv6 length")
      end
    2 ->
      let left = groups(List.get(sides, 0), false)?
      let right = groups(List.get(sides, 1), true)?
      let omitted = 8 - List.length(left) - List.length(right)
      if omitted <= 0 do
        return Err("invalid IPv6 compression")
      end
      let zeros = for _ in 0..omitted do
        0
      end
      Ok(V6(left ++ zeros ++ right))
    _ -> Err("repeated IPv6 compression")
  end
end

pub fn ip_hole_end(src :: ScanInput, at :: Int, limit :: Int) -> Int do
  # A dotted quad ends before port punctuation or an adjacent word.
  let dotted = scan_while(src, at, min_int(limit, at + 16), fn c -> digit(c) || c == 46 end)
  if dotted > at && dotted - at <= 15 do
    case slice(src, at, dotted) do
      Ok(text) ->
        case ipv4(text) do
          Ok(_) -> return dotted
          Err(_) -> ()
        end
      Err(_) -> ()
    end
  end
  # The longest standard IPv6 spelling includes an embedded dotted quad.
  let stop = scan_while(src,
    at,
    min_int(limit, at + 46),
    fn c -> hex_digit(c) || c == 46 || c == 58 end)
  if stop - at > 45 || stop <= at do
    return at
  end
  case slice(src, at, stop) do
    Ok(text) ->
      if !String.contains(text, ":") do
        return at
      end
      case address(text) do
        Ok(_) -> stop
        Err(_) -> at
      end
    Err(_) -> at
  end
end

fn hex_string(value :: Int) -> String do
  let alphabet = "0123456789abcdef"
  let last = value % 16
  let char = String.slice(alphabet, last, last + 1)
  if value < 16 do
    char
  else
    hex_string(value / 16) <> char
  end
end

pub fn mask_ip(text :: String) -> String!String do
  let parsed = address(text)?
  case parsed do
    V4(parts) ->
      Ok(List.get(parts, 0) <> "." <> List.get(parts, 1) <> "." <> List.get(parts, 2) <> ".0/24")
    V6(parts) ->
      let a = List.get(parts, 0)
      let b = List.get(parts, 1)
      let c = List.get(parts, 2)
      # After /48 truncation the trailing run of zeros is always the longest.
      let prefix = if c != 0 do
        hex_string(a) <> ":" <> hex_string(b) <> ":" <> hex_string(c)
      else if b != 0 do
        hex_string(a) <> ":" <> hex_string(b)
      else if a != 0 do
        hex_string(a)
      else
        ""
      end
      Ok(prefix <> "::/48")
  end
end
