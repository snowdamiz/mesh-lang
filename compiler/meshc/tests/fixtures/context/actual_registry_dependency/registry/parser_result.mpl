from ParserRuntime.ResultJson import binary64
from ParserRuntime.Value import integer_token, property, string_property
from RecordJson import JsonValue, parse_json_value

# Compare JSON numbers as decimals without going through binary64. This
# preserves exact integers and fractions inside structured field values.
fn decimal_parts(text :: String) -> Option<(String, Int)> do
  let parts = String.split(String.to_lower(text), "e")
  let mantissa = String.split(List.head(parts), ".")
  let whole = List.head(mantissa)
  let unsigned = if String.starts_with(whole, "-") do
    String.slice(whole, 1, String.length(whole))
  else
    whole
  end
  let fraction = if List.length(mantissa) == 2 do
    List.get(mantissa, 1)
  else
    ""
  end
  let digits = Regex.replace(~r/\A0+/, unsigned <> fraction, "")
  if digits == "" do
    return Some(("0", 0))
  end
  let significant = Regex.replace(~r/0+\z/, digits, "")
  let exponent = if List.length(parts) == 1 do
    Some(0)
  else
    String.to_int(List.get(parts, 1))
  end
  case exponent do
    Some(exp) ->
      let offset = String.length(digits) - String.length(significant) - String.length(fraction)
      if (offset > 0 && exp > 9223372036854775807 - offset)
        || (offset < 0 && exp < -9223372036854775807 - 1 - offset) do
        return None
      end
      let sign = if String.starts_with(whole, "-") do
        "-"
      else
        ""
      end
      Some((sign <> significant, exp + offset))
    _ -> None
  end
end

fn same_number(left :: String, right :: String) -> Bool do
  if left == right do
    return true
  end
  case (decimal_parts(left), decimal_parts(right)) do
    (Some((a, exp_a)), Some((b, exp_b))) -> a == b && exp_a == exp_b
    _ -> false
  end
end

pub fn confidence_in_range(token :: String) -> Bool do
  case decimal_parts(token) do
    Some((digits, exponent)) ->
      digits == "0"
        || !String.starts_with(digits, "-")
          && (exponent < 1 - String.length(digits) || (digits == "1" && exponent == 0))
    None -> false
  end
end

fn object_values(entries :: List<(String, JsonValue)>, key :: String) -> List<JsonValue> do
  for (name, value) in entries when name == key do
    value
  end
end

pub fn same_json(left :: JsonValue, right :: JsonValue) -> Bool do
  case (left, right) do
    (JsonNull, JsonNull) -> true
    (JsonBool(a), JsonBool(b)) -> a == b
    (JsonString(a), JsonString(b)) -> a == b
    (JsonNumber(a), JsonNumber(b)) -> same_number(a, b)
    (JsonArray(a), JsonArray(b)) -> same_array(a, b)
    (JsonObject(a), JsonObject(b)) ->
      if List.length(a) != List.length(b) do
        return false
      end
      for (key, _) in a do
        if !same_array(object_values(a, key), object_values(b, key)) do
          return false
        end
      end
      true
    _ -> false
  end
end

fn same_array(a :: List<JsonValue>, b :: List<JsonValue>) -> Bool do
  if List.length(a) != List.length(b) do
    return false
  end
  for index in 0..List.length(a) do
    if !same_json(List.get(a, index), List.get(b, index)) do
      return false
    end
  end
  true
end

fn has_bits(text :: String, actual :: String) -> Bool do
  case String.to_float(text) do
    Some(n) ->
      if n == 0.0 || (n - n) == 0.0 do
        binary64(n) == actual
      else
        false
      end
    None -> false
  end
end

pub fn matches_expectation(field :: JsonValue, expected :: JsonValue) -> Bool!String do
  let status = string_property(field, "status")?
  case (status, expected) do
    ("missing", JsonNull) -> return Ok(true)
    ("dropped", JsonNull) -> return Ok(true)
    ("redacted", JsonNull) -> return Ok(true)
    ("ok", _) -> ()
    _ -> return Ok(false)
  end
  let kind = string_property(field, "type")?
  let equal = case (kind, expected, property(field, "value")) do
    ("int", JsonNumber(_), Some(JsonString(actual))) ->
      case integer_token(expected) do
        Ok(n) -> Int.to_string(n) == actual
        Err(_) -> false
      end
    # Wide Int64 test expectations can also use the same canonical decimal
    # string as the runtime result. Never coerce a string through binary64
    # or accept padded, fractional or exponent spellings as integer strings.
    ("int", JsonString(text), Some(JsonString(actual))) -> text == actual
    ("float", JsonNumber(text), Some(JsonString(actual))) -> has_bits(text, actual)
    ("timestamp", JsonNumber(_), Some(actual)) ->
      case (integer_token(expected), integer_token(actual)) do
        (Ok(a), Ok(b)) -> a == b
        _ -> false
      end
    ("int", _, _) -> false
    ("float", _, _) -> false
    ("timestamp", _, _) -> false
    (_, _, Some(actual)) -> same_json(expected, actual)
    _ -> false
  end
  Ok(equal)
end

pub fn same_sql_value(kind :: String, expected :: JsonValue, sql :: JsonValue) -> Bool!String do
  case (kind, expected, sql) do
    ("timestamp", JsonNumber(token), JsonString(text)) -> Ok(token == text)
    ("json", _, JsonString(text)) ->
      let decoded = parse_json_value(text)?
      Ok(same_json(expected, decoded))
    ("timestamp", _, _) -> Ok(false)
    ("json", _, _) -> Ok(false)
    _ -> Ok(same_json(expected, sql))
  end
end
