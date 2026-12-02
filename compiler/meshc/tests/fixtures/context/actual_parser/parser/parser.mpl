from Record import (
  RawRecord,
  TemplateCapture
)
from RecordJson import (
  JsonValue,
  encode_json_value,
  parse_json_value
)
from ParserRuntime.Cursor import (
  ScanInput,
  literal_at,
  scan_input
)
from ParserRuntime.Scan import (
  ParserCapture,
  ParserHoleClass,
  inner_edge_end,
  next_inner_edge,
  scan_hole
)
from ParserRuntime.Transform import (
  FieldResult,
  FieldType,
  ParserContext,
  Transform,
  compile_transform,
  field_type,
  parse_field
)
from ParserRuntime.Value import (
  array,
  array_property,
  integer_token,
  optional_string,
  property,
  required,
  string,
  string_property,
  strings
)

pub type ParserInput do
  TextInput(String)
  ObjectInput(JsonValue)
  ArgsInput(TemplateCapture)
end

pub type MatchResult do
  NoMatch
  Matched(List<(String, FieldResult)>)
end

type Segment do
  Literal(String, ScanInput)
  Hole(String, ParserHoleClass)
end

type FieldSource do
  HoleSource(String)
  PathSource(List<String>)
  ArgSource(Int)
end

struct Field do
  name :: String
  source :: FieldSource
  field_type :: FieldType
  transforms :: List<Transform>
end

type Pattern do
  TextPattern(List<Segment>)
  ObjectPattern(List<List<String>>, Option<(List<String>, List<Segment>)>)
  ArgsPattern(List<String>)
end

pub struct ParserSpec do
  pattern :: Pattern
  fields :: List<Field>
end

fn hole_class(name :: String) -> ParserHoleClass!String do
  case name do
    "word" -> Ok(Word)
    "int" -> Ok(IntegerHole)
    "float" -> Ok(FloatHole)
    "uuid" -> Ok(Uuid)
    "hex" -> Ok(HexHole)
    "ip" -> Ok(Ip)
    "time" -> Ok(TimeHole)
    "quoted" -> Ok(Quoted)
    "json" -> Ok(JsonHole)
    "until" -> Ok(Until)
    "rest" -> Ok(Rest)
    _ -> Err("unknown hole class")
  end
end

fn add_segments(values :: List<JsonValue>,
  segments :: List<Segment>,
  seen :: Set<String>) -> List<Segment>!String do
  if List.length(values) == 0 do
    return Ok(segments)
  end
  let value = List.head(values)
  let tail = List.tail(values)
  case property(value, "lit") do
    Some(entry) ->
      let lit = string(entry)?
      if lit == "" do
        return Err("empty literal")
      end
      add_segments(tail, [Literal(lit, scan_input(lit))] ++ segments, seen)
    None ->
      let name = string_property(value, "hole")?
      if Set.contains(seen, name) do
        return Err("duplicate hole: " <> name)
      end
      let label = optional_string(value, "class", "word")?
      let class = hole_class(label)?
      let next = if List.length(tail) == 0 do
        None
      else
        case property(List.head(tail), "lit") do
          Some(entry) ->
            let lit = string(entry)?
            Some(lit)
          _ -> None
        end
      end
      if label == "rest" && List.length(tail) != 0 do
        return Err("rest hole must be last")
      end
      if label == "until" && Option.is_none(next) do
        return Err("until hole needs a following literal")
      end
      add_segments(tail, [Hole(name, class)] ++ segments, Set.add(seen, name))
  end
end

fn compile_segments(value :: JsonValue) -> List<Segment>!String do
  let entries = array_property(value, "segments")?
  if List.length(entries) == 0 do
    return Err("empty text pattern")
  end
  let reversed = add_segments(entries, [], Set.new())?
  Ok(List.reverse(reversed))
end

fn key_path(path :: String) -> List<String>!String do
  let parts = String.split(path, ".")
  for part in parts do
    if part == "" do
      return Err("empty key path component")
    end
  end
  Ok(parts)
end

fn key_paths(paths :: List<String>, result :: List<List<String>>) -> List<List<String>>!String do
  if List.length(paths) == 0 do
    return Ok(List.reverse(result))
  end
  let path = key_path(List.head(paths))?
  key_paths(List.tail(paths), [path] ++ result)
end

fn compile_object(value :: JsonValue) -> Pattern!String do
  let shape = array_property(value, "shape")?
  let shape_names = strings(shape)?
  if List.length(shape_names) == 0 do
    return Err("empty object shape")
  end
  let paths = key_paths(shape_names, [])?
  case property(value, "message") do
    None -> Ok(ObjectPattern(paths, None))
    Some(message) ->
      let text = string_property(message, "path")?
      let path = key_path(text)?
      let segments = compile_segments(message)?
      Ok(ObjectPattern(paths, Some((path, segments))))
  end
end

fn compile_pattern(value :: JsonValue) -> Pattern!String do
  let kind = string_property(value, "kind")?
  case kind do
    "text" ->
      let segments = compile_segments(value)?
      Ok(TextPattern(segments))
    "object" -> compile_object(value)
    "args" ->
      let parts = array_property(value, "strings")?
      let literals = strings(parts)?
      if List.length(literals) == 0 do
        return Err("empty args template")
      end
      Ok(ArgsPattern(literals))
    _ -> Err("unknown match kind")
  end
end

fn has_hole(segments :: List<Segment>, name :: String) -> Bool do
  if List.length(segments) == 0 do
    return false
  end
  case List.head(segments) do
    Hole(candidate, _) ->
      if candidate == name do
        return true
      end
    _ -> ()
  end
  has_hole(List.tail(segments), name)
end

fn compile_hole_source(value :: JsonValue, segments :: List<Segment>) -> FieldSource!String do
  let name = string_property(value, "hole")?
  if !has_hole(segments, name) do
    return Err("unknown hole: " <> name)
  end
  Ok(HoleSource(name))
end

fn compile_path_source(value :: JsonValue) -> FieldSource!String do
  let path = string_property(value, "path")?
  let parts = key_path(path)?
  Ok(PathSource(parts))
end

fn compile_source(value :: JsonValue, pattern :: Pattern) -> FieldSource!String do
  case pattern do
    TextPattern(segments) -> compile_hole_source(value, segments)
    ObjectPattern(_, Some((_, segments))) ->
      if Option.is_some(property(value, "hole")) do
        compile_hole_source(value, segments)
      else
        compile_path_source(value)
      end
    ObjectPattern(_, None) -> compile_path_source(value)
    ArgsPattern(literals) ->
      let entry = required(value, "arg")?
      let index = integer_token(entry)?
      if index < 0 || index >= List.length(literals) - 1 do
        return Err("arg outside template")
      end
      Ok(ArgSource(index))
  end
end

fn add_transforms(entries :: List<JsonValue>,
  pii :: String,
  result :: List<Transform>) -> List<Transform>!String do
  if List.length(entries) == 0 do
    return Ok(List.reverse(result))
  end
  let op = compile_transform(List.head(entries), pii)?
  add_transforms(List.tail(entries), pii, [op] ++ result)
end

fn compile_field(value :: JsonValue, pattern :: Pattern) -> Field!String do
  let name = string_property(value, "name")?
  let from = required(value, "from")?
  let source = compile_source(from, pattern)?
  let label = string_property(value, "type")?
  let target = field_type(label)?
  let pii = optional_string(value, "pii", "none")?
  let transforms = case property(value, "transforms") do
    None -> []
    Some(list) ->
      let entries = array(list)?
      add_transforms(entries, pii, [])?
  end
  Ok(Field { name: name, source: source, field_type: target, transforms: transforms })
end

fn add_fields(entries :: List<JsonValue>,
  pattern :: Pattern,
  fields :: List<Field>,
  seen :: Set<String>) -> List<Field>!String do
  if List.length(entries) == 0 do
    return Ok(List.reverse(fields))
  end
  let field = compile_field(List.head(entries), pattern)?
  if Set.contains(seen, field.name) do
    return Err("duplicate field: " <> field.name)
  end
  add_fields(List.tail(entries), pattern, [field] ++ fields, Set.add(seen, field.name))
end

# The public JSON Schema owns document validation. Compilation checks the
# execution shape and resolves field references before the loader caches it.
pub fn compile_spec(spec :: JsonValue) -> ParserSpec!String do
  let version = required(spec, "spec_version")?
  if (integer_token(version)?) != 1 do
    return Err("unsupported spec version")
  end
  let matcher = required(spec, "match")?
  let pattern = compile_pattern(matcher)?
  let entries = array_property(spec, "fields")?
  let fields = add_fields(entries, pattern, [], Set.new())?
  Ok(ParserSpec { pattern: pattern, fields: fields })
end

pub fn decode_spec(spec :: String) -> ParserSpec!String do
  let decoded = parse_json_value(spec)?
  compile_spec(decoded)
end

fn scan_segments(src :: ScanInput,
  at :: Int,
  segments :: List<Segment>,
  edge_start :: Int,
  edge_stop :: Int,
  bindings :: Map<String, ParserCapture>) -> Map<String, ParserCapture>!String do
  if List.length(segments) == 0 do
    if at == src.size do
      return Ok(bindings)
    end
    return Err("trailing input")
  end
  let tail = List.tail(segments)
  case List.head(segments) do
    Literal(_, lit) ->
      if !literal_at(src, at, lit) do
        return Err("literal did not match")
      end
      scan_segments(src, at + lit.size, tail, edge_start, edge_stop, bindings)
    Hole(name, class) ->
      let following = if List.length(tail) == 0 do
        None
      else
        case List.head(tail) do
          Literal(text, lit) -> Some((text, lit))
          _ -> None
        end
      end
      let (stop, value) = scan_hole(src, at, class, following, List.length(tail))?
      let start = if edge_stop <= at && edge_start < src.size do
        next_inner_edge(src, edge_stop, at)
      else
        edge_start
      end
      let end_byte = if start == edge_start do
        edge_stop
      else
        inner_edge_end(src, start)
      end
      let capture = if at < stop && start < stop && at < end_byte do
        InnerEdgeCapture
      else
        value
      end
      scan_segments(src, stop, tail, start, end_byte, Map.put(bindings, name, capture))
  end
end

fn match_text(line :: String, segments :: List<Segment>) -> Map<String, ParserCapture>!String do
  if Bytes.length(Bytes.from_utf8(line)) > 65536 do
    return Err("text exceeds 64 KiB")
  end
  let src = scan_input(line)
  let start = next_inner_edge(src, 0, 0)
  scan_segments(src, 0, segments, start, inner_edge_end(src, start), Map.new())
end

fn path_value(value :: JsonValue, path :: List<String>) -> Option<JsonValue> do
  if List.length(path) == 0 do
    return Some(value)
  end
  case property(value, List.head(path)) do
    None
    Some(entry) -> path_value(entry, List.tail(path))
  end
end

fn bounded(value :: JsonValue) -> Bool do
  case encode_json_value(value) do
    Ok(encoded) -> Bytes.length(Bytes.from_utf8(encoded)) <= 65536
    Err(_) -> false
  end
end

fn match_object(object :: JsonValue,
  shape :: List<List<String>>,
  message :: Option<(List<String>, List<Segment>)>) -> Map<String, ParserCapture>!String do
  if !bounded(object) do
    return Err("object exceeds 64 KiB")
  end
  for path in shape do
    if Option.is_none(path_value(object, path)) do
      return Err("required path missing")
    end
  end
  case message do
    None -> Ok(Map.new())
    Some((path, segments)) ->
      let raw = Option.ok_or(path_value(object, path), "message path missing")?
      let text = string(raw)?
      match_text(text, segments)
  end
end

fn match_args(tpl :: TemplateCapture,
  strings :: List<String>) -> Map<String, ParserCapture>!String do
  let n = List.length(strings)
  if List.length(tpl.strings) != n || List.length(tpl.args) != n - 1 do
    return Err("args count differs")
  end
  for i in 0..n do
    if List.get(tpl.strings, i) != List.get(strings, i) do
      return Err("args literals differ")
    end
  end
  let payload = JsonArray([
    JsonArray(List.map(tpl.strings, fn lit -> JsonString(lit) end)),
    JsonArray(tpl.args)
  ])
  if !bounded(payload) do
    return Err("args exceed 64 KiB")
  end
  Ok(Map.new())
end

fn match_input(input :: ParserInput, pattern :: Pattern) -> Map<String, ParserCapture>!String do
  case (input, pattern) do
    (TextInput(line), TextPattern(segments)) -> match_text(line, segments)
    (ObjectInput(object), ObjectPattern(shape, message)) -> match_object(object, shape, message)
    (ArgsInput(tpl), ArgsPattern(strings)) -> match_args(tpl, strings)
    _ -> Err("wrong input kind")
  end
end

fn field_input(source :: FieldSource,
  input :: ParserInput,
  holes :: Map<String, ParserCapture>) -> Option<ParserCapture> do
  case (source, input) do
    (HoleSource(name), _) ->
      if Map.has_key(holes, name) do
        Some(Map.get(holes, name))
      else
        None
      end
    (PathSource(path), ObjectInput(object)) ->
      case path_value(object, path) do
        Some(value) -> Some(CapturedValue(value))
        _ -> None
      end
    (ArgSource(i), ArgsInput(tpl)) -> Some(CapturedValue(List.get(tpl.args, i)))
    _ -> None
  end
end

pub fn run(spec :: ParserSpec, input :: ParserInput, context :: ParserContext) -> MatchResult do
  case match_input(input, spec.pattern) do
    Err(_) -> NoMatch
    Ok(holes) ->
      let fields = for field in spec.fields do
        let parsed = case field_input(field.source, input, holes) do
          None -> Missing
          Some(raw) -> parse_field(raw, field.field_type, field.transforms, context)
        end
        (field.name, parsed)
      end
      Matched(fields)
  end
end

pub fn run_record(spec :: ParserSpec,
  record :: RawRecord,
  context :: ParserContext) -> MatchResult do
  case spec.pattern do
    ArgsPattern(_) ->
      case record.tpl do
        Some(tpl) -> run(spec, ArgsInput(tpl), context)
        None -> NoMatch
      end
    _ ->
      case record.body do
        Some(JsonString(line)) -> run(spec, TextInput(line), context)
        Some(JsonObject(members)) -> run(spec, ObjectInput(JsonObject(members)), context)
        _ -> NoMatch
      end
  end
end
