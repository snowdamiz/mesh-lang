from Parser import (
  ParserInput,
  compile_spec,
  run
)
from ParserRuntime.ResultJson import result_json
from ParserRuntime.Transform import (
  ParserContext,
  default_context
)
from ParserRuntime.Value import (
  array_property,
  integer_token,
  property,
  required,
  string_property,
  strings
)
from Record import TemplateCapture
from RecordJson import (
  JsonValue,
  encode_json_value,
  parse_json_value
)

fn read_input(value :: JsonValue) -> ParserInput!String do
  let kind = string_property(value, "kind")?
  case kind do
    "text" ->
      let line = string_property(value, "line")?
      Ok(TextInput(line))
    "object" ->
      let body = required(value, "object")?
      Ok(ObjectInput(body))
    "args" ->
      let literals = array_property(value, "strings")?
      let parts = strings(literals)?
      let args = array_property(value, "args")?
      Ok(ArgsInput(TemplateCapture { strings: parts, args: args }))
    _ -> Err("unknown vector input")
  end
end

fn context_property(suite :: JsonValue, vector :: JsonValue, key :: String) -> Option<JsonValue> do
  case property(vector, key) do
    Some(value)
    None -> property(suite, key)
  end
end

fn vector_context(suite :: JsonValue, vector :: JsonValue) -> ParserContext!String do
  let defaults = default_context()
  let year = case context_property(suite, vector, "reference_ts_ms") do
    None -> defaults.syslog_year
    Some(entry) ->
      let ms = integer_token(entry)?
      let dt = DateTime.from_unix_ms(ms)?
      let text = String.slice(DateTime.to_iso8601(dt), 0, 4)
      Option.ok_or(String.to_int(text), "invalid reference year")?
  end
  case context_property(suite, vector, "hmac_keys") do
    None -> Ok(ParserContext { syslog_year: year, hash_keys: None })
    Some(keys) ->
      let edge = Bytes.from_utf8(string_property(keys, "edge")?)
      let server = Bytes.from_utf8(string_property(keys, "server")?)
      Ok(ParserContext { syslog_year: year, hash_keys: Some((edge, server)) })
  end
end

fn execute_vector(vector :: JsonValue, suite_context :: JsonValue) -> JsonValue!String do
  let spec_value = required(vector, "spec")?
  let spec = compile_spec(spec_value)?
  let input_value = required(vector, "input")?
  let input = read_input(input_value)?
  let context_value = case property(vector, "context") do
    None -> JsonObject([])
    Some(value) -> value
  end
  let context = vector_context(suite_context, context_value)?
  Ok(result_json(run(spec, input, context)))
end

fn execute_vectors(vectors :: List<JsonValue>,
  context :: JsonValue,
  results :: List<JsonValue>) -> List<JsonValue>!String do
  if List.length(vectors) == 0 do
    return Ok(List.reverse(results))
  end
  let vector = List.head(vectors)
  let id = string_property(vector, "id")?
  case execute_vector(vector, context) do
    Ok(output) ->
      let entry = JsonObject([("id", JsonString(id)), ("result", output)])
      execute_vectors(List.tail(vectors), context, [entry] ++ results)
    Err(reason) -> Err(id <> ": " <> reason)
  end
end

fn run_suite(input_path :: String, output_path :: String) -> Unit!String do
  let contents = File.read(input_path)?
  let suite = parse_json_value(contents)?
  let version = required(suite, "schema_version")?
  if (integer_token(version)?) != 1 do
    return Err("unsupported vector suite version")
  end
  let name = string_property(suite, "suite")?
  let context = required(suite, "context")?
  let vectors = array_property(suite, "vectors")?
  let results = execute_vectors(vectors, context, [])?
  let output = JsonObject([
    ("schema_version", version),
    ("suite", JsonString(name)),
    ("results", JsonArray(results))
  ])
  let data = encode_json_value(output)?
  if Bytes.length(Bytes.from_utf8(data)) >= 16777216 do
    return Err("result file exceeds the runner limit")
  end
  File.write(output_path, data <> "\n")
end

fn main() do
  let args = Env.args()
  if List.length(args) != 3 do
    println("usage: bind-parser-vectors INPUT.json OUTPUT.json")
    Process.exit(2)
  end
  case run_suite(List.get(args, 1), List.get(args, 2)) do
    Ok(_) -> ()
    Err(reason) ->
      println(reason)
      Process.exit(1)
  end
end
