from MatchTime import time_ends
from MatchTokens import slice_text
from ParserRuntime.Address import ip_hole_end
from ParserRuntime.Cursor import (
  ScanInput,
  byte,
  hex_digit,
  min_int,
  number_end,
  scan_while
)
from ParserRuntime.Scan import token_prefix

pub type HoleClass do
  Uuid
  Ip
  Time
  Quoted
  JsonValue
  Integer
  Decimal
  Hex
  Word
  Until
  Rest
end deriving(Eq, Hash)

pub fn wildcard_order() -> List<HoleClass> do
  [Uuid, Ip, Time, Quoted, JsonValue, Integer, Decimal, Hex, Word, Until, Rest]
end

pub fn ranked_wildcards(present :: List<HoleClass>) -> List<(HoleClass, Int)> do
  let classes = wildcard_order()
  for index in 0..List.length(classes) when List.contains(present, List.get(classes, index)) do
    (List.get(classes, index), index + 1)
  end
end

fn uuid_stop(source :: ScanInput, at :: Int, limit :: Int) -> Int do
  let stop = at + 36
  if stop > limit do
    return at
  end
  for i in 0..36 do
    let c = byte(source, at + i)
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

fn hex_stop(source :: ScanInput, at :: Int, limit :: Int) -> Int do
  let x = byte(source, at + 1)
  let start = if at + 2 <= limit && byte(source, at) == 48 && (x == 120 || x == 88) do
    at + 2
  else
    at
  end
  let stop = scan_while(source, start, limit, hex_digit)
  if stop == start do
    at
  else
    stop
  end
end

fn number_stop(source :: ScanInput, at :: Int, limit :: Int, decimal :: Bool) -> Int do
  let stop = number_end(source, at, limit, decimal)
  if stop == at do
    return at
  end
  let text = slice_text(source, at, stop)
  let valid = if decimal do
    case String.to_float(text) do
      Some(value) -> value >= -1.7976931348623157e308 && value <= 1.7976931348623157e308
      None -> false
    end
  else
    case String.to_int(text) do
      Some(_) -> true
      None -> false
    end
  end
  if valid do
    stop
  else
    at
  end
end

fn quoted_stop(source :: ScanInput, at :: Int, quote :: Int) -> Int do
  if at >= source.size do
    return -1
  end
  case byte(source, at) do
    92 -> quoted_stop(source, at + 2, quote)
    c when c == quote -> at + 1
    _ -> quoted_stop(source, at + 1, quote)
  end
end

fn json_stop(source :: ScanInput, at :: Int, depth :: Int) -> Int do
  if depth == 0 do
    return at
  end
  if at < 0 || at >= source.size || depth > 128 do
    return -1
  end
  case byte(source, at) do
    34 -> json_stop(source, quoted_stop(source, at + 1, 34), depth)
    91 -> json_stop(source, at + 1, depth + 1)
    123 -> json_stop(source, at + 1, depth + 1)
    93 -> json_stop(source, at + 1, depth - 1)
    125 -> json_stop(source, at + 1, depth - 1)
    _ -> json_stop(source, at + 1, depth)
  end
end

fn structured_stop(class :: HoleClass, source :: ScanInput, at :: Int) -> Int do
  let first = byte(source, at)
  case class do
    Quoted when first == 34 || first == 39 -> quoted_stop(source, at + 1, first)
    JsonValue when first == 91 || first == 123 ->
      let stop = json_stop(source, at + 1, 1)
      if stop <= at do
        return at
      end
      case Json.parse(slice_text(source, at, stop)) do
        Ok(_) -> stop
        Err(_) -> at
      end
    _ -> at
  end
end

pub fn redaction_stop(source :: ScanInput, at :: Int, limit :: Int) -> Int do
  let (stop, _) = token_prefix(source, at)
  if stop <= limit do
    stop
  else
    at
  end
end

pub fn scalar_bound(class :: HoleClass, source :: ScanInput, at :: Int, limit :: Int) -> Int do
  case class do
    Integer -> number_end(source, at, limit, false)
    Decimal -> number_end(source, at, limit, true)
    Hex ->
      let stop = hex_stop(source, at, limit)
      # A literal starting at x can still follow a bare zero.
      if stop == at && byte(source, at) == 48 do
        at + 1
      else
        stop
      end
    Ip -> min_int(limit, at + 45)
    _ -> at
  end
end

pub fn typed_ends(class :: HoleClass, source :: ScanInput, at :: Int, limit :: Int) -> List<Int> do
  if class == HoleClass.Time do
    return time_ends(source, at)
  end
  let stop = case class do
    Uuid -> uuid_stop(source, at, limit)
    Ip -> ip_hole_end(source, at, limit)
    Integer -> number_stop(source, at, limit, false)
    Decimal -> number_stop(source, at, limit, true)
    Hex -> hex_stop(source, at, limit)
    _ -> structured_stop(class, source, at)
  end
  if stop > at do
    [stop]
  else
    []
  end
end
