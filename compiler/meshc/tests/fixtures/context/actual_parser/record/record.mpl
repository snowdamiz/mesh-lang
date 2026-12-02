from RecordJson import (
  JsonValue,
  parse_json_value,
  encode_json_value
)

pub struct RawRecord do
  project_id :: Int
  env :: String
  service_name :: String
  release :: String
  ts :: Int
  observed_ts :: Int
  severity :: Int
  body :: Option<JsonValue>
  tpl :: Option<TemplateCapture>
  callsite :: Option<CallSite>
  attrs :: Map<String, String>
  trace_id :: Option<String>
  span_id :: Option<String>
  edge :: Option<EdgeCapture>
end

pub struct TemplateCapture do
  strings :: List<String>
  args :: List<JsonValue>
end

pub struct CallSite do
  file :: String
  line :: Int
  column :: Option<Int>
  function :: Option<String>
end

pub struct EdgeCapture do
  template :: String
  parser_version :: Int
  fields :: Map<String, JsonValue>
end

# Decode a normalized record from a gateway-written segment.
pub fn decode_segment_record(text :: String) -> RawRecord!String do
  let object = parse_json_value(text)?
  let fields = as_map(object)?
  let project_id = required(fields, "project_id", as_int)?
  let observed_ts = required(fields, "observed_ts", as_int)?
  decode_fields(fields, project_id, observed_ts)
end

# The caller supplies the project from ingest-key authentication and the receive
# time from the gateway clock. This decoder accepts the normalized record shape.
pub fn decode_ingest_record(text :: String,
  authenticated_project_id :: Int,
  received_at_ns :: Int) -> RawRecord!String do
  let object = parse_json_value(text)?
  let fields = as_map(object)?
  decode_fields(fields, authenticated_project_id, received_at_ns)
end

fn decode_fields(fields :: Map<String, JsonValue>,
  project_id :: Int,
  observed_ts :: Int) -> RawRecord!String do
  let env = required(fields, "env", as_string)?
  let service_name = required(fields, "service", as_string)?
  let release = required(fields, "release", as_string)?
  let ts = required(fields, "ts", as_int)?
  let severity = required(fields, "severity", as_int)?
  let severity = checked_severity(severity)?
  let body = field(fields, "body")
  let tpl = optional(fields, "tpl", as_template)?
  let callsite = optional(fields, "callsite", as_callsite)?
  let attrs = required(fields, "attrs", as_attrs)?
  let trace_id = optional(fields, "trace_id", as_string)?
  let span_id = optional(fields, "span_id", as_string)?
  let edge = optional(fields, "edge", as_edge)?
  Ok(RawRecord {
    project_id: project_id,
    env: env,
    service_name: service_name,
    release: release,
    ts: ts,
    observed_ts: observed_ts,
    severity: severity,
    body: body,
    tpl: tpl,
    callsite: callsite,
    attrs: attrs,
    trace_id: trace_id,
    span_id: span_id,
    edge: edge
  })
end

fn checked_severity(severity :: Int) -> Int!String do
  if severity >= 0 && severity <= 24 do
    Ok(severity)
  else
    Err("severity: expected an integer from 0 through 24")
  end
end

fn field(fields :: Map<String, JsonValue>, name :: String) -> Option<JsonValue> do
  if Map.has_key(fields, name) do
    Some(Map.get(fields, name))
  else
    None
  end
end

fn required(fields :: Map<String, JsonValue>, name :: String, decode) do
  case field(fields, name) do
    Some(value) -> with_field_error(name, decode(value))
    None -> Err("missing field: #{name}")
  end
end

fn optional(fields :: Map<String, JsonValue>, name :: String, decode) do
  case field(fields, name) do
    None -> Ok(None)
    Some(JsonNull) -> Ok(None)
    Some(value) ->
      let decoded = with_field_error(name, decode(value))?
      Ok(Some(decoded))
  end
end

fn with_field_error(name :: String, result) do
  case result do
    Ok(_) -> result
    Err(message) -> Err("#{name}: #{message}")
  end
end

fn as_map(value :: JsonValue) -> Map<String, JsonValue>!String do
  case value do
    JsonObject(members) -> collect_fields(members, Map.new())
    _ -> Err("expected an object")
  end
end

fn collect_fields(members :: List<(String, JsonValue)>,
  fields :: Map<String, JsonValue>) -> Map<String, JsonValue>!String do
  if List.length(members) == 0 do
    return Ok(fields)
  end
  let (name, value) = List.head(members)
  if Map.has_key(fields, name) do
    Err("duplicate key: #{name}")
  else
    collect_fields(List.tail(members), Map.put(fields, name, value))
  end
end

fn as_string(value :: JsonValue) -> String!String do
  case value do
    JsonString(text) -> Ok(text)
    _ -> Err("expected a string")
  end
end

fn as_int(value :: JsonValue) -> Int!String do
  case value do
    JsonNumber(token) ->
      case String.to_int(token) do
        Some(number) -> Ok(number)
        None -> Err("expected a signed 64-bit integer")
      end
    _ -> Err("expected a signed 64-bit integer")
  end
end

fn as_array(value :: JsonValue) -> List<JsonValue>!String do
  case value do
    JsonArray(values) -> Ok(values)
    _ -> Err("expected an array")
  end
end

fn as_strings(value :: JsonValue) -> List<String>!String do
  let values = as_array(value)?
  collect_strings(values, [])
end

fn collect_strings(values :: List<JsonValue>, strings :: List<String>) -> List<String>!String do
  if List.length(values) == 0 do
    Ok(strings)
  else
    let text = as_string(List.head(values))?
    collect_strings(List.tail(values), List.append(strings, text))
  end
end

fn as_attrs(value :: JsonValue) -> Map<String, String>!String do
  let fields = as_map(value)?
  collect_attrs(Map.to_list(fields), Map.new())
end

fn collect_attrs(entries :: List<(String, JsonValue)>,
  attrs :: Map<String, String>) -> Map<String, String>!String do
  if List.length(entries) == 0 do
    Ok(attrs)
  else
    let (name, value) = List.head(entries)
    let text = with_field_error(name, as_string(value))?
    collect_attrs(List.tail(entries), Map.put(attrs, name, text))
  end
end

fn as_template(value :: JsonValue) -> TemplateCapture!String do
  let fields = as_map(value)?
  let strings = required(fields, "strings", as_strings)?
  let args = required(fields, "args", as_array)?
  Ok(TemplateCapture { strings: strings, args: args })
end

fn as_callsite(value :: JsonValue) -> CallSite!String do
  let fields = as_map(value)?
  let file = required(fields, "file", as_string)?
  let line = required(fields, "line", as_int)?
  let column = optional(fields, "column", as_int)?
  let function = optional(fields, "function", as_string)?
  Ok(CallSite { file: file, line: line, column: column, function: function })
end

fn as_edge(value :: JsonValue) -> EdgeCapture!String do
  let members = as_map(value)?
  let template = required(members, "template", as_string)?
  let version = required(members, "parser_version", as_int)?
  let fields = required(members, "fields", as_map)?
  Ok(EdgeCapture { template: template, parser_version: version, fields: fields })
end

fn number(value :: Int) -> JsonValue do
  JsonNumber(String.from(value))
end

fn optional_member(name :: String, value, encode) -> List<(String, JsonValue)> do
  case value do
    None -> []
    Some(contents) -> [(name, encode(contents))]
  end
end

fn template_value(tpl :: TemplateCapture) -> JsonValue do
  JsonObject([
    ("strings", JsonArray(List.map(tpl.strings, fn text -> JsonString(text) end))),
    ("args", JsonArray(tpl.args))
  ])
end

fn callsite_value(callsite :: CallSite) -> JsonValue do
  let members = [("file", JsonString(callsite.file)), ("line", number(callsite.line))]
  JsonObject(members
    ++ optional_member("column", callsite.column, number)
    ++ optional_member("function", callsite.function, fn text -> JsonString(text) end))
end

fn edge_value(edge :: EdgeCapture) -> JsonValue do
  JsonObject([
    ("template", JsonString(edge.template)),
    ("parser_version", number(edge.parser_version)),
    ("fields", JsonObject(Map.to_list(edge.fields)))
  ])
end

pub fn encode_record(record :: RawRecord) -> String!String do
  let severity = checked_severity(record.severity)?
  let identity = [
    ("project_id", number(record.project_id)),
    ("env", JsonString(record.env)),
    ("service", JsonString(record.service_name)),
    ("release", JsonString(record.release))
  ]
  let times = [
    ("ts", number(record.ts)),
    ("observed_ts", number(record.observed_ts)),
    ("severity", number(severity))
  ]
  let attrs = List.map(Map.to_list(record.attrs),
    fn pair do
      case pair do
        (key, value) -> (key, JsonString(value))
      end
    end)
  let members = identity
    ++ times
    ++ optional_member("body", record.body, fn value -> value end)
    ++ optional_member("tpl", record.tpl, template_value)
    ++ optional_member("callsite", record.callsite, callsite_value)
    ++ [("attrs", JsonObject(attrs))]
    ++ optional_member("trace_id", record.trace_id, fn text -> JsonString(text) end)
    ++ optional_member("span_id", record.span_id, fn text -> JsonString(text) end)
    ++ optional_member("edge", record.edge, edge_value)
  encode_json_value(JsonObject(members))
end
