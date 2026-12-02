from Parser import ParserSpec, compile_spec
from ParserResult import confidence_in_range
from ParserRuntime.Value import (
  array_property,
  integer_token,
  optional_string,
  property,
  required,
  string,
  string_property,
  strings
)
from RecordJson import JsonValue, parse_json_value

pub struct DraftTest do
  sample :: JsonValue
  expect :: List<(String, JsonValue)>
end

pub struct ParserDraft do
  template_id :: String
  event_name :: String
  version :: Int
  status :: String
  origin :: String
  release_commit :: Option<String>
  mesh :: ParserSpec
  kind :: String
  strings :: List<String>
  tests :: List<DraftTest>
  has_json_hole :: Bool
end

# Both persisted parser versions and project identities have a positive
# UInt32 domain, even though PostgreSQL stores them in bigint columns.
pub fn valid_publication_number(number :: Int) -> Bool do
  number >= 1 && number <= 4294967295
end

fn members(value :: JsonValue) -> List<(String, JsonValue)>!String do
  case value do
    JsonObject(entries) -> Ok(entries)
    _ -> Err("expected object")
  end
end

fn check_unique(value :: JsonValue) -> Unit!String do
  case value do
    JsonObject(entries) ->
      let names = List.map(entries,
        fn(entry) do
          let (key, _) = entry
          key
        end)
      if Set.size(Set.from_list(names)) != List.length(names) do
        return Err("duplicate JSON member")
      end
      for entry in entries do
        let (_, child) = entry
        check_unique(child)?
      end
      Ok(())
    JsonArray(items) ->
      for item in items do
        check_unique(item)?
      end
      Ok(())
    _ -> Ok(())
  end
end

fn keys(value :: JsonValue, allowed :: List<String>) -> Unit!String do
  let entries = members(value)?
  for entry in entries do
    let (key, _) = entry
    if !List.contains(allowed, key) do
      return Err("unknown parser spec property")
    end
  end
  Ok(())
end

fn optional_text(value :: JsonValue, key :: String) -> Unit!String do
  case property(value, key) do
    None -> Ok(())
    Some(item) ->
      let text = string(item)?
      if text == "" do
        Err("empty parser spec string")
      else
        Ok(())
      end
  end
end

fn optional_line(value :: JsonValue) -> Unit!String do
  case property(value, "line") do
    None -> Ok(())
    Some(item) ->
      if (integer_token(item)?) < 1 do
        Err("invalid source line")
      else
        Ok(())
      end
  end
end

fn source_commit(value :: JsonValue) -> Option<String>!String do
  let kind = string_property(value, "kind")?
  case kind do
    "mined" -> keys(value, ["kind", "logger", "valid_from_commit"])?
    "callsite" ->
      keys(value, ["kind", "repo", "path", "line", "symbol", "logger", "valid_from_commit"])?
      let repo = string_property(value, "repo")?
      let path = string_property(value, "path")?
      let line = required(value, "line")?
      if String.trim(repo) == "" || String.trim(path) == "" || (integer_token(line)?) < 1 do
        return Err("invalid callsite source")
      end
    "sdk_template" ->
      keys(value, ["kind", "repo", "path", "line", "symbol", "logger", "valid_from_commit"])?
      optional_text(value, "repo")?
      optional_text(value, "path")?
      optional_line(value)?
    _ -> return Err("invalid parser source kind")
  end
  optional_text(value, "symbol")?
  optional_text(value, "logger")?
  case property(value, "valid_from_commit") do
    None -> Ok(None)
    Some(item) ->
      let commit = string(item)?
      if !Regex.is_match(~r/\A[0-9a-fA-F]{7,40}\z/, commit) do
        return Err("invalid source commit")
      end
      Ok(Some(commit))
  end
end

fn check_name(name :: String) -> Unit!String do
  if !Regex.is_match(~r/\A[a-z][a-z0-9_]*\z/, name) do
    return Err("invalid parser identifier")
  end
  Ok(())
end

fn check_path(path :: String) -> Unit!String do
  if !Regex.is_match(~r/\A[^.\s]+(?:\.[^.\s]+)*\z/, path) do
    return Err("invalid parser key path")
  end
  Ok(())
end

fn text_has_json(value :: JsonValue) -> Bool!String do
  let segments = array_property(value, "segments")?
  let holes = for segment in segments do
    case property(segment, "lit") do
      Some(_) ->
        keys(segment, ["lit"])?
        false
      None ->
        keys(segment, ["hole", "class"])?
        let name = string_property(segment, "hole")?
        check_name(name)?
        let class = optional_string(segment, "class", "word")?
        class == "json"
    end
  end
  Ok(List.contains(holes, true))
end

fn check_match(value :: JsonValue, kind :: String) -> Bool!String do
  case kind do
    "text" ->
      keys(value, ["kind", "segments"])?
      text_has_json(value)
    "object" ->
      keys(value, ["kind", "shape", "message"])?
      let paths = strings(array_property(value, "shape")?)?
      if Set.size(Set.from_list(paths)) != List.length(paths) do
        return Err("duplicate object shape path")
      end
      for path in paths do
        check_path(path)?
      end
      case property(value, "message") do
        None -> Ok(false)
        Some(message) ->
          keys(message, ["path", "segments"])?
          check_path(string_property(message, "path")?)?
          text_has_json(message)
      end
    "args" ->
      keys(value, ["kind", "strings"])?
      Ok(false)
    _ -> Err("invalid parser match kind")
  end
end

fn check_transform(value :: JsonValue) -> Unit!String do
  let op = string_property(value, "op")?
  case op do
    "cast" -> keys(value, ["op", "to"])
    "scale" -> keys(value, ["op", "mul", "div"])
    "unit" -> keys(value, ["op", "from", "to"])
    "parse_time" -> keys(value, ["op", "format"])
    "lower" -> keys(value, ["op"])
    "enum_map" ->
      keys(value, ["op", "map", "default"])?
      optional_text(value, "default")
    "hash" -> check_token_transform(value, ["op", "kind"])
    "mask" -> check_token_transform(value, ["op", "mode", "kind"])
    "drop" -> keys(value, ["op"])
    _ -> Err("unknown parser transform")
  end
end

fn check_token_transform(value :: JsonValue, allowed :: List<String>) -> Unit!String do
  keys(value, allowed)?
  case property(value, "kind") do
    None -> Ok(())
    Some(item) -> check_name(string(item)?)
  end
end

fn check_evidence(value :: JsonValue) -> Unit!String do
  keys(value, ["kind", "expr", "path", "line", "reason"])?
  if List.length(members(value)?) == 0 do
    return Err("empty parser field evidence")
  end
  case property(value, "kind") do
    None -> ()
    Some(item) ->
      if !List.contains(["hole", "payload_key", "sample"], string(item)?) do
        return Err("invalid parser evidence kind")
      end
  end
  optional_text(value, "expr")?
  optional_text(value, "path")?
  optional_text(value, "reason")?
  optional_line(value)
end

fn check_field(value :: JsonValue, kind :: String, has_message :: Bool) -> String!String do
  keys(value,
    [
      "id",
      "name",
      "from",
      "type",
      "semantic",
      "entity",
      "unit",
      "pii",
      "transforms",
      "confidence",
      "evidence"
    ])?
  let id = string_property(value, "id")?
  if !Regex.is_match(~r/\Afld_[0-9A-Za-z]{4,64}\z/, id) do
    return Err("invalid parser field id")
  end
  check_name(string_property(value, "name")?)?
  let semantic = string_property(value, "semantic")?
  if !Regex.is_match(~r/\Aid\.[a-z][a-z0-9_]*\z/, semantic)
    && !List.contains([
        "unknown",
        "money",
        "duration",
        "count",
        "bytes",
        "ratio",
        "http.status",
        "http.method",
        "url.path",
        "error.type",
        "error.message",
        "email",
        "ip",
        "user_agent",
        "geo.country",
        "version",
        "flag",
        "text"
      ],
      semantic) do
    return Err("invalid parser field semantic")
  end
  let pii = optional_string(value, "pii", "none")?
  if !List.contains([
      "none",
      "pseudonymous_id",
      "email",
      "phone",
      "ip",
      "name",
      "address",
      "secret",
      "free_text"
    ],
    pii) do
    return Err("invalid parser field PII class")
  end
  case property(value, "entity") do
    None -> ()
    Some(item) -> check_name(string(item)?)?
  end
  optional_text(value, "unit")?
  case property(value, "confidence") do
    None -> ()
    Some(JsonNumber(token)) ->
      if !confidence_in_range(token) do
        return Err("invalid parser field confidence")
      end
    _ -> return Err("invalid parser field confidence")
  end
  case property(value, "evidence") do
    None -> ()
    Some(item) -> check_evidence(item)?
  end
  let from = required(value, "from")?
  case kind do
    "text" -> keys(from, ["hole"])?
    "args" -> keys(from, ["arg"])?
    _ ->
      if has_message && Option.is_some(property(from, "hole")) do
        keys(from, ["hole"])?
      else
        keys(from, ["path"])?
        check_path(string_property(from, "path")?)?
      end
  end
  if Option.is_some(property(value, "transforms")) do
    for op in array_property(value, "transforms")? do
      check_transform(op)?
    end
  end
  Ok(id)
end

fn draft_test(value :: JsonValue, kind :: String) -> DraftTest!String do
  optional_text(value, "description")?
  let expect = members(required(value, "expect")?)?
  let sample = case kind do
    "text" ->
      keys(value, ["line", "expect", "description"])?
      JsonString(string_property(value, "line")?)
    "object" ->
      keys(value, ["object", "expect", "description"])?
      let object = required(value, "object")?
      let _ = members(object)?
      object
    _ ->
      keys(value, ["args", "expect", "description"])?
      JsonArray(array_property(value, "args")?)
  end
  Ok(DraftTest { sample: sample, expect: expect })
end

pub fn read_draft(raw :: String) -> ParserDraft!String do
  let value = parse_json_value(raw)?
  check_unique(value)?
  keys(value,
    [
      "spec_version",
      "template",
      "event",
      "version",
      "status",
      "origin",
      "source",
      "match",
      "fields",
      "tests"
    ])?
  let template_id = string_property(value, "template")?
  let event_name = string_property(value, "event")?
  let version = integer_token(required(value, "version")?)?
  let status = string_property(value, "status")?
  let origin = string_property(value, "origin")?
  if !Regex.is_match(~r/\Atpl_[0-9A-Za-z]{4,64}\z/, template_id)
    || !Regex.is_match(~r/\A[a-z][a-z0-9_]*(?:\.[a-z][a-z0-9_]*)*\z/, event_name)
    || !valid_publication_number(version)
    || !List.contains(["provisional", "active"], status)
    || !List.contains(["agent", "user"], origin) do
    return Err("invalid parser draft identity")
  end
  let release_commit = source_commit(required(value, "source")?)?
  let pattern = required(value, "match")?
  let kind = string_property(pattern, "kind")?
  let has_json_hole = check_match(pattern, kind)?
  let has_message = Option.is_some(property(pattern, "message"))
  let fields = array_property(value, "fields")?
  let field_ids = for field in fields do
    check_field(field, kind, has_message)?
  end
  if Set.size(Set.from_list(field_ids)) != List.length(field_ids) do
    return Err("duplicate parser field id")
  end
  let mesh = compile_spec(value)?
  let entries = array_property(value, "tests")?
  if List.length(entries) == 0 do
    return Err("parser spec needs at least one test")
  end
  let tests = for entry in entries do
    draft_test(entry, kind)?
  end
  let literals = if kind == "args" do
    strings(array_property(pattern, "strings")?)?
  else
    []
  end
  Ok(ParserDraft {
    template_id: template_id,
    event_name: event_name,
    version: version,
    status: status,
    origin: origin,
    release_commit: release_commit,
    mesh: mesh,
    kind: kind,
    strings: literals,
    tests: tests,
    has_json_hole: has_json_hole
  })
end
