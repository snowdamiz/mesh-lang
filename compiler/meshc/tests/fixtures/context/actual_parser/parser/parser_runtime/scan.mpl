from RecordJson import (
  JsonValue,
  parse_json_value
)
from ParserRuntime.Cursor import (
  ScanInput,
  ascii_space,
  byte,
  digit,
  find_literal,
  hex_digit,
  literal_at,
  lower_alpha,
  number_end,
  scan_while,
  scan_input,
  slice
)
from ParserRuntime.Address import ip_hole_end
from ParserRuntime.Timestamp import time_hole_end

pub type ParserCapture do
  CapturedText(String)
  CapturedJson(String, JsonValue)
  CapturedValue(JsonValue)
  CapturedInteger(String)
  CapturedFloat(String)
  InnerEdgeCapture
end

pub type ParserHoleClass do
  Word
  IntegerHole
  FloatHole
  Uuid
  HexHole
  Ip
  TimeHole
  Quoted
  JsonHole
  Until
  Rest
end

fn uuid_end(src :: ScanInput, at :: Int) -> Int do
  let stop = at + 36
  if stop > src.size do
    return at
  end
  for i in 0..36 do
    let c = byte(src, at + i)
    if i == 8 || i == 13 || i == 18 || i == 23 do
      if c != 45 do
        return at
      end
    else if !hex_digit(c) do
      return at
    end
  end
  stop
end

fn hex_end(src :: ScanInput, at :: Int, limit :: Int) -> Int do
  let x = byte(src, at + 1)
  let start = if at + 2 <= limit && byte(src, at) == 48 && (x == 120 || x == 88) do
    at + 2
  else
    at
  end
  let stop = scan_while(src, start, limit, hex_digit)
  if stop == start do
    at
  else
    stop
  end
end

fn quoted_end(src :: ScanInput, at :: Int, quote :: Int) -> Int do
  if at >= src.size do
    return -1
  end
  let c = byte(src, at)
  if c == quote do
    return at + 1
  end
  if c == 92 do
    quoted_end(src, at + 2, quote)
  else
    quoted_end(src, at + 1, quote)
  end
end

fn normalized_quote(src :: ScanInput, start :: Int, stop :: Int, quote :: Int) -> String!String do
  let body = slice(src, start + 1, stop - 1)?
  if String.contains(body, "\0") do
    return Err("NUL in quoted value")
  end
  # Protect escaped backslashes before rewriting quote escapes. NUL is
  # forbidden in the input and restored before the JSON decoder sees it.
  let pairs = String.replace(body, "\\\\", "\0")
  let apostrophes = String.replace(pairs, "\\'", "'")
  let quotes = if quote == 39 do
    let bare = String.replace(apostrophes, "\\\"", "\"")
    String.replace(bare, "\"", "\\\"")
  else
    apostrophes
  end
  Ok("\"" <> String.replace(quotes, "\0", "\\\\") <> "\"")
end

fn quoted_value(src :: ScanInput, start :: Int, stop :: Int, quote :: Int) -> String!String do
  let encoded = if quote == 34 do
    let raw = slice(src, start, stop)?
    if String.contains(raw, "\\'") do
      normalized_quote(src, start, stop, quote)?
    else
      raw
    end
  else
    normalized_quote(src, start, stop, quote)?
  end
  let decoded = Json.parse(encoded)?
  Json.as_string(decoded)
end

fn json_end(src :: ScanInput, at :: Int, depth :: Int) -> Int do
  if at >= src.size || depth > 129 do
    return -1
  end
  case byte(src, at) do
    34 ->
      let stop = quoted_end(src, at + 1, 34)
      if stop < 0 do
        -1
      else
        json_end(src, stop, depth)
      end
    123 -> json_end(src, at + 1, depth + 1)
    91 -> json_end(src, at + 1, depth + 1)
    125 ->
      if depth == 1 do
        at + 1
      else
        json_end(src, at + 1, depth - 1)
      end
    93 ->
      if depth == 1 do
        at + 1
      else
        json_end(src, at + 1, depth - 1)
      end
    _ -> json_end(src, at + 1, depth)
  end
end

pub type RedactionToken do
  NoToken
  MaskMarker
  PseudonymTag
  InnerEdgeTag
end

fn known_kind(kind :: String) -> Bool do
  case kind do
    "address" -> true
    "auth_header" -> true
    "card" -> true
    "email" -> true
    "free_text" -> true
    "hash" -> true
    "high_entropy" -> true
    "ip" -> true
    "jwt" -> true
    "kv_secret" -> true
    "long_digits" -> true
    "name" -> true
    "phone" -> true
    "private_key" -> true
    "pseudonymous_id" -> true
    "redacted" -> true
    "secret" -> true
    "url_credentials" -> true
    "us_ssn" -> true
    "vendor_token" -> true
    _ -> false
  end
end

fn lower_hex(c :: Int) -> Bool do
  digit(c) || (c >= 97 && c <= 102)
end

fn kind_char(c :: Int) -> Bool do
  lower_alpha(c) || digit(c) || c == 95
end

fn tag_category(src :: ScanInput, start :: Int, stop :: Int) -> RedactionToken do
  let size = stop - start
  if size == 16 && scan_while(src, start, stop, lower_hex) == stop do
    PseudonymTag
  else if size == 65
    && byte(src, start) == 126
    && scan_while(src, start + 1, stop, lower_hex) == stop do
    InnerEdgeTag
  else
    MaskMarker
  end
end

fn token_kind_end(src :: ScanInput, at :: Int) -> Int do
  if byte(src, at) != 60 || !lower_alpha(byte(src, at + 1)) do
    return at
  end
  scan_while(src, at + 2, src.size, kind_char)
end

pub fn token_prefix(src :: ScanInput, at :: Int) -> (Int, RedactionToken) do
  let kind_end = token_kind_end(src, at)
  if kind_end == at do
    return (at, NoToken)
  end
  let kind = case slice(src, at + 1, kind_end) do
    Ok(text) -> text
    Err(_) -> return (at, NoToken)
  end
  if !known_kind(kind) do
    return (at, NoToken)
  end
  case byte(src, kind_end) do
    62 -> (kind_end + 1, MaskMarker)
    58 ->
      let start = kind_end + 1
      let stop = scan_while(src,
        start,
        src.size,
        fn c -> c >= 33 && c <= 126 && c != 60 && c != 62 end)
      if stop > start && byte(src, stop) == 62 do
        (stop + 1, tag_category(src, start, stop))
      else
        (at, NoToken)
      end
    _ -> (at, NoToken)
  end
end

pub fn inner_edge_end(src :: ScanInput, at :: Int) -> Int do
  let kind_end = token_kind_end(src, at)
  if kind_end == at || byte(src, kind_end) != 58 || byte(src, kind_end + 1) != 126 do
    return at
  end
  let digest = kind_end + 2
  let end_of_digest = digest + 64
  if byte(src, end_of_digest) == 62
    && scan_while(src, digest, end_of_digest, lower_hex) == end_of_digest do
    end_of_digest + 1
  else
    at
  end
end

# A label cannot contain '<'. Candidate labels are disjoint, and probing a
# digest examines at most 64 bytes. A tail call advances without a range list.
pub fn next_inner_edge(src :: ScanInput, offset :: Int, capture_start :: Int) -> Int do
  if offset >= src.size do
    src.size
  else
    let stop = inner_edge_end(src, offset)
    if stop == offset do
      next_inner_edge(src, offset + 1, capture_start)
    else if stop <= capture_start do
      next_inner_edge(src, stop, capture_start)
    else
      offset
    end
  end
end

pub fn contains_inner_edge(text :: String) -> Bool do
  if !String.contains(text, "<") do
    return false
  end
  let src = scan_input(text)
  next_inner_edge(src, 0, 0) < src.size
end

pub fn json_contains_inner_edge(value :: JsonValue) -> Bool do
  case value do
    JsonString(text) -> contains_inner_edge(text)
    JsonArray(values) ->
      for entry in values do
        if json_contains_inner_edge(entry) do
          return true
        end
      end
      false
    JsonObject(members) ->
      # RecordJson retains every pair, including overwritten names.
      for (name, entry) in members do
        if contains_inner_edge(name) || json_contains_inner_edge(entry) do
          return true
        end
      end
      false
    _ -> false
  end
end

pub fn token_category(text :: String) -> RedactionToken do
  if !String.starts_with(text, "<") || !String.ends_with(text, ">") do
    return NoToken
  end
  let src = scan_input(text)
  let (stop, category) = token_prefix(src, 0)
  if stop == src.size do
    category
  else if inner_edge_end(src, 0) == src.size do
    InnerEdgeTag
  else
    NoToken
  end
end

fn text_capture(src :: ScanInput, at :: Int, stop :: Int) -> (Int, ParserCapture)!String do
  let captured = slice(src, at, stop)?
  Ok((stop, CapturedText(captured)))
end

pub fn scan_hole(src :: ScanInput,
  at :: Int,
  class :: ParserHoleClass,
  following :: Option<(String, ScanInput)>,
  remaining :: Int) -> (Int, ParserCapture)!String do
  case class do
    Rest -> return text_capture(src, at, src.size)
    Until ->
      let (lit, _) = Option.ok_or(following, "until requires a literal")?
      let stop = find_literal(src, at, lit, 32, src.size)?
      return text_capture(src, at, stop)
    _ -> ()
  end
  let (token, _) = token_prefix(src, at)
  let token = if token == at do
    inner_edge_end(src, at)
  else
    token
  end
  if token > at do
    let bounded = case following do
      Some((_, lit)) -> literal_at(src, token, lit)
      None ->
        case class do
          Word -> token == src.size || ascii_space(byte(src, token))
          _ -> token == src.size || remaining != 0
        end
    end
    if bounded do
      return text_capture(src, at, token)
    end
  end
  case class do
    Quoted ->
      let quote = byte(src, at)
      if quote != 34 && quote != 39 do
        return Err("expected quote")
      end
      let stop = quoted_end(src, at + 1, quote)
      if stop < 0 do
        return Err("unclosed quote")
      end
      let captured = quoted_value(src, at, stop, quote)?
      Ok((stop, CapturedText(captured)))
    JsonHole ->
      let c = byte(src, at)
      if c != 123 && c != 91 do
        return Err("expected JSON object or array")
      end
      let stop = json_end(src, at + 1, 1)
      if stop < 0 do
        return Err("unclosed JSON")
      end
      let encoded = slice(src, at, stop)?
      let captured = parse_json_value(encoded)?
      Ok((stop, CapturedJson(encoded, captured)))
    _ ->
      let stop = case class do
        Uuid -> uuid_end(src, at)
        TimeHole -> time_hole_end(src, at)
        _ -> scalar_stop(src, at, class, following)?
      end
      if stop <= at do
        return Err("hole did not match")
      end
      let text = slice(src, at, stop)?
      let capture = case class do
        IntegerHole -> CapturedInteger(text)
        FloatHole -> CapturedFloat(text)
        _ -> CapturedText(text)
      end
      Ok((stop, capture))
  end
end

fn scalar_end(src :: ScanInput, at :: Int, class :: ParserHoleClass, limit :: Int) -> Int do
  case class do
    Word -> scan_while(src, at, limit, fn c -> !ascii_space(c) end)
    IntegerHole -> number_end(src, at, limit, false)
    FloatHole -> number_end(src, at, limit, true)
    HexHole -> hex_end(src, at, limit)
    Ip -> ip_hole_end(src, at, limit)
    _ -> at
  end
end

fn scalar_stop(src :: ScanInput,
  at :: Int,
  class :: ParserHoleClass,
  following :: Option<(String, ScanInput)>) -> Int!String do
  case following do
    None -> Ok(scalar_end(src, at, class, src.size))
    Some((text, _)) ->
      let limit = find_literal(src, at, text, 32, src.size)?
      if scalar_end(src, at, class, limit) == limit do
        Ok(limit)
      else
        Err("incomplete lexeme before following literal")
      end
  end
end
