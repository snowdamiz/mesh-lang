from RecordJson import JsonValue
from ParserRuntime.Cursor import (
  number_end,
  scan_input,
  scan_while
)

pub fn property(value :: JsonValue, key :: String) -> Option<JsonValue> do
  case value do
    JsonObject(members) -> member(members, key, List.length(members) - 1)
    _ -> None
  end
end

fn member(members :: List<(String, JsonValue)>, key :: String, index :: Int) -> Option<JsonValue> do
  if index < 0 do
    return None
  end
  let (name, value) = List.get(members, index)
  if name == key do
    Some(value)
  else
    member(members, key, index - 1)
  end
end

pub fn required(value :: JsonValue, key :: String) -> JsonValue!String do
  Option.ok_or(property(value, key), "missing " <> key)
end

pub fn string(value :: JsonValue) -> String!String do
  case value do
    JsonString(text) -> Ok(text)
    _ -> Err("expected string")
  end
end

pub fn string_property(value :: JsonValue, key :: String) -> String!String do
  let entry = required(value, key)?
  string(entry)
end

pub fn optional_string(value :: JsonValue, key :: String, fallback :: String) -> String!String do
  case property(value, key) do
    None -> Ok(fallback)
    Some(entry) -> string(entry)
  end
end

pub fn array(value :: JsonValue) -> List<JsonValue>!String do
  case value do
    JsonArray(entries) -> Ok(entries)
    _ -> Err("expected array")
  end
end

pub fn array_property(value :: JsonValue, key :: String) -> List<JsonValue>!String do
  let entry = required(value, key)?
  array(entry)
end

pub fn strings(values :: List<JsonValue>) -> List<String>!String do
  if List.length(values) == 0 do
    return Ok([])
  end
  let head = string(List.head(values))?
  let rest = strings(List.tail(values))?
  Ok([head] ++ rest)
end

pub fn strict_int(text :: String) -> Int!String do
  let src = scan_input(text)
  if src.size == 0 || number_end(src, 0, src.size, false) != src.size do
    return Err("type_mismatch")
  end
  Option.ok_or(String.to_int(text), "int_overflow")
end

# JSON numbers can spell an exact integer with a decimal point or exponent.
# Normalize the token before conversion so an int64 never passes through Float.
pub fn json_integer(text :: String) -> Int!String do
  decimal_integer(text, 0, false)
end

pub fn seconds_milliseconds(text :: String) -> Int!String do
  decimal_integer(text, 3, true)
end

fn fraction_below_one(truncate :: Bool) -> Int!String do
  if truncate do
    Ok(0)
  else
    Err("type_mismatch")
  end
end

fn decimal_integer(text :: String, places :: Int, truncate :: Bool) -> Int!String do
  let parts = String.split(String.to_lower(text), "e")
  let coefficient = List.get(parts, 0)
  let mantissa = String.split(coefficient, ".")
  if places == 0 && List.length(parts) == 1 && List.length(mantissa) == 1 do
    return strict_int(text)
  end
  let src = scan_input(text)
  if src.size == 0 || number_end(src, 0, src.size, true) != src.size do
    return Err("type_mismatch")
  end
  let whole = List.get(mantissa, 0)
  let negative = String.starts_with(whole, "-")
  let unsigned = if negative || String.starts_with(whole, "+") do
    String.slice(whole, 1, String.length(whole))
  else
    whole
  end
  let fraction = if List.length(mantissa) == 2 do
    List.get(mantissa, 1)
  else
    ""
  end
  # The complete number_end check already requires a mantissa digit and a
  # following digit after any point. The whole part may be empty.
  let digits = unsigned <> fraction
  let digits_source = scan_input(digits)
  let first = scan_while(digits_source, 0, digits_source.size, fn ch -> ch == 48 end)
  if first == digits_source.size do
    return Ok(0)
  end
  let exponent = if List.length(parts) == 1 do
    0
  else
    let encoded = List.get(parts, 1)
    case String.to_int(encoded) do
      Some(n) -> n
      None ->
        if String.starts_with(encoded, "-") do
          return fraction_below_one(truncate)
        end
        return Err("int_overflow")
    end
  end
  if exponent > src.size + 19 do
    return Err("int_overflow")
  end
  if exponent < 0 - src.size - places do
    return fraction_below_one(truncate)
  end
  let shift = exponent + places - String.length(fraction)
  let stop = digits_source.size + shift
  if stop <= first do
    return fraction_below_one(truncate)
  end
  if !truncate
    && shift < 0
    && scan_while(digits_source,
      stop,
      digits_source.size,
      fn ch -> ch == 48 end) != digits_source.size do
    return Err("type_mismatch")
  end
  if stop - first > 19 do
    return Err("int_overflow")
  end
  let significant = String.slice(digits, first, stop)
  let padded = if shift > 0 do
    significant <> String.repeat("0", shift)
  else
    significant
  end
  let signed = if negative do
    "-" <> padded
  else
    padded
  end
  Option.ok_or(String.to_int(signed), "int_overflow")
end

pub fn integer_token(value :: JsonValue) -> Int!String do
  case value do
    JsonNumber(text) -> json_integer(text)
    _ -> Err("expected number")
  end
end
