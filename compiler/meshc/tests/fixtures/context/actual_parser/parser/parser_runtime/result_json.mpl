from RecordJson import (
  JsonValue
)
from Parser import MatchResult
from ParserRuntime.Transform import (
  FieldResult,
  FieldValue
)

fn normalize(n :: Float, exp :: Int) -> (Float, Int) do
  if n >= 2.0 do
    normalize(n / 2.0, exp + 1)
  else if n < 1.0 && exp > -1022 do
    normalize(n * 2.0, exp - 1)
  else
    (n, exp)
  end
end

fn nibble(value :: Int) -> String do
  String.slice("0123456789abcdef", value, value + 1)
end

fn hex_digits(value :: Int, digits :: Int, suffix :: String) -> String do
  if digits == 0 do
    return suffix
  end
  hex_digits(value / 16, digits - 1, nibble(value % 16) <> suffix)
end

# Mesh exposes Float arithmetic but no bit cast. Power-of-two scaling is
# exact, including for subnormals, so it recovers the stored fraction bits.
pub fn binary64(value :: Float) -> String do
  let negative = value < 0.0 || (value == 0.0 && 1.0 / value < 0.0)
  let sign = if negative do
    8
  else
    0
  end
  if value == 0.0 do
    return nibble(sign) <> "000000000000000"
  end
  let magnitude = if negative do
    0.0 - value
  else
    value
  end
  let (fraction, exp) = normalize(magnitude, 0)
  let (biased_exp, significand) = if fraction < 1.0 do
    (0, fraction)
  else
    (exp + 1023, fraction - 1.0)
  end
  let trailing = Float.to_int(significand * 4503599627370496.0)
  nibble(sign + biased_exp / 256)
    <> hex_digits(biased_exp % 256, 2, "")
    <> hex_digits(trailing, 13, "")
end

fn typed(kind :: String, value :: JsonValue) -> JsonValue do
  JsonObject([("status", JsonString("ok")), ("type", JsonString(kind)), ("value", value)])
end

fn parsed_value(value :: FieldValue) -> JsonValue do
  case value do
    StringValue(text) -> typed("string", JsonString(text))
    IntValue(n) -> typed("int", JsonString(Int.to_string(n)))
    FloatValue(n) -> typed("float", JsonString(binary64(n)))
    BoolValue(b) -> typed("bool", JsonBool(b))
    TimestampValue(n) -> typed("timestamp", JsonNumber(Int.to_string(n)))
    EnumValue(text) -> typed("enum", JsonString(text))
    JsonField(raw) -> typed("json", raw)
  end
end

fn field_result(result :: FieldResult) -> JsonValue do
  case result do
    Parsed(value) -> parsed_value(value)
    ParseFailure(code) -> JsonObject([
      ("status", JsonString("parse_error")),
      ("code", JsonString(code))
    ])
    Redacted(token) -> JsonObject([
      ("status", JsonString("redacted")),
      ("token", JsonString(token))
    ])
    Dropped -> JsonObject([("status", JsonString("dropped"))])
    Missing -> JsonObject([("status", JsonString("missing"))])
  end
end

pub fn result_json(result :: MatchResult) -> JsonValue do
  case result do
    NoMatch -> JsonObject([("matched", JsonBool(false))])
    Matched(results) ->
      let fields = for entry in results do
        let (name, result) = entry
        (name, field_result(result))
      end
      JsonObject([("matched", JsonBool(true)), ("fields", JsonObject(fields))])
  end
end
