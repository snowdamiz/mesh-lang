# Numbers retain their JSON token so decimals and wide integers survive a round trip.
# Object members retain their order, including repeated keys in free-form payloads.
pub type JsonValue do
  JsonNull
  JsonBool(Bool)
  JsonNumber(String)
  JsonString(String)
  JsonArray(List<JsonValue>)
  JsonObject(List<(String, JsonValue)>)
end

fn is_number(token :: String) -> Bool do
  Regex.is_match(~r/\A-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?\z/, token)
end

pub fn parse_json_value(text :: String) -> JsonValue!String do
  # The inserted separator cannot appear unescaped in JSON source.
  if String.contains(text, "\0") do
    return Err("unexpected NUL in JSON")
  end
  let marked = Regex.replace(~r/("(?:[^"\\]|\\.)*"|[^"{}\[\]:, \t\r\n]+|[{}\[\]:,])|[ \t\r\n]+/s,
    text,
    "\0\${1}\0")
  let tokens = List.filter(String.split(marked, "\0"), fn token -> token != "" end)
  let (value, rest) = parse_value(tokens, 0)?
  if List.length(rest) == 0 do
    Ok(value)
  else
    Err("unexpected text after JSON value")
  end
end

fn next_token(tokens :: List<String>) -> (String, List<String>)!String do
  if List.length(tokens) == 0 do
    Err("unexpected end of JSON")
  else
    Ok((List.head(tokens), List.tail(tokens)))
  end
end

fn decode_string(token :: String) -> String!String do
  let value = Json.parse(token)?
  Json.as_string(value)
end

# Lists copy on append outside an actor. Merge equally sized chunks so that
# each element is copied at most once per doubling.
fn append_chunk<T>(chunks :: List<List<T>>, part :: List<T>) -> List<List<T>> do
  if List.length(chunks) == 0 do
    return [part]
  end
  let last = List.head(chunks)
  if List.length(last) == List.length(part) do
    append_chunk(List.tail(chunks), last ++ part)
  else
    [part] ++ chunks
  end
end

fn parse_value(tokens :: List<String>, depth :: Int) -> (JsonValue, List<String>)!String do
  if depth > 128 do
    return Err("JSON nesting exceeds 128 levels")
  end
  let (token, rest) = next_token(tokens)?
  case token do
    "null" -> Ok((JsonNull, rest))
    "true" -> Ok((JsonBool(true), rest))
    "false" -> Ok((JsonBool(false), rest))
    "[" ->
      let (next, following) = next_token(rest)?
      if next == "]" do
        Ok((JsonArray([]), following))
      else
        parse_array(rest, depth + 1, [])
      end
    "{" ->
      let (next, following) = next_token(rest)?
      if next == "}" do
        Ok((JsonObject([]), following))
      else
        parse_object(rest, depth + 1, [])
      end
    _ ->
      if String.starts_with(token, "\"") do
        let value = decode_string(token)?
        Ok((JsonString(value), rest))
      else if is_number(token) do
        Ok((JsonNumber(token), rest))
      else
        Err("expected JSON value")
      end
  end
end

fn parse_array(tokens :: List<String>,
  depth :: Int,
  values :: List<List<JsonValue>>) -> (JsonValue, List<String>)!String do
  let (value, rest) = parse_value(tokens, depth)?
  let items = append_chunk(values, [value])
  let (separator, following) = next_token(rest)?
  case separator do
    "]" -> Ok((JsonArray(List.flatten(List.reverse(items))), following))
    "," -> parse_array(following, depth, items)
    _ -> Err("expected ',' or ']' in JSON array")
  end
end

fn parse_object(tokens :: List<String>,
  depth :: Int,
  members :: List<List<(String, JsonValue)>>) -> (JsonValue, List<String>)!String do
  let (token, rest) = next_token(tokens)?
  let key = decode_string(token)?
  let (colon, after_colon) = next_token(rest)?
  if colon != ":" do
    return Err("expected ':' after JSON object key")
  end
  let (value, after_value) = parse_value(after_colon, depth)?
  let entries = append_chunk(members, [(key, value)])
  let (separator, following) = next_token(after_value)?
  case separator do
    "}" -> Ok((JsonObject(List.flatten(List.reverse(entries))), following))
    "," -> parse_object(following, depth, entries)
    _ -> Err("expected ',' or '}' in JSON object")
  end
end

pub fn encode_json_value(value :: JsonValue) -> String!String do
  render_value(value, 0)
end

fn render_value(value :: JsonValue, depth :: Int) -> String!String do
  if depth > 128 do
    return Err("JSON nesting exceeds 128 levels")
  end
  case value do
    JsonNull -> Ok("null")
    JsonBool(boolean) -> Ok(Json.encode_bool(boolean))
    JsonNumber(token) ->
      if is_number(token) do
        Ok(token)
      else
        Err("invalid JSON number")
      end
    JsonString(string) -> Ok(Json.encode_string(string))
    JsonArray(values) ->
      let parts = render_items(values, depth + 1, [])?
      Ok("[" <> String.join(parts, ",") <> "]")
    JsonObject(members) ->
      let parts = render_members(members, depth + 1, [])?
      Ok("{" <> String.join(parts, ",") <> "}")
  end
end

fn render_items(values :: List<JsonValue>,
  depth :: Int,
  parts :: List<List<String>>) -> List<String>!String do
  if List.length(values) == 0 do
    Ok(List.flatten(List.reverse(parts)))
  else
    let text = render_value(List.head(values), depth)?
    render_items(List.tail(values), depth, append_chunk(parts, [text]))
  end
end

fn render_members(members :: List<(String, JsonValue)>,
  depth :: Int,
  parts :: List<List<String>>) -> List<String>!String do
  if List.length(members) == 0 do
    Ok(List.flatten(List.reverse(parts)))
  else
    let (key, value) = List.head(members)
    let text = render_value(value, depth)?
    let member = Json.encode_string(key) <> ":" <> text
    render_members(List.tail(members), depth, append_chunk(parts, [member]))
  end
end
